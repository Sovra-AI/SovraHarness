//! Scoped per-turn recall. Queries and evidence reads have one deadline and pause epoch.

use crate::remembering::MemoryControl;
use futures::{StreamExt as _, TryStreamExt as _, stream};
use sovra_core::{
    Episode, Fact, MAX_MEMORY_PRIMARY_ITEMS, MemoryContext, MemoryError, MemoryReader,
    MemorySearch, MemoryStore, RecalledFact, Timestamp, fuse_rrf,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

const RECALL_DEADLINE: Duration = Duration::from_secs(2);
const RELATED_DEADLINE: Duration = Duration::from_millis(200);
const FINAL_POLICY_RESERVE: Duration = Duration::from_millis(100);
const EVIDENCE_RESERVE: Duration = Duration::from_millis(400);
const KEYWORD_READ_CONCURRENCY: usize = 4;
/// Matches checked against their sources before the best are used.
const FUSED: usize = 72;
const BACKGROUND_USED: usize = 8;
/// Recent details looked through when some belong to projects.
const RECENT_WITH_PROJECTS: usize = 40;

async fn read_before<T>(
    deadline: Instant,
    read: impl Future<Output = Result<T, MemoryError>>,
) -> Result<T, MemoryError> {
    tokio::time::timeout_at(deadline, read)
        .await
        .map_err(|_| MemoryError::Backend("Saved evidence took too long to check.".into()))?
}

/// Question-independent reads: the "About you" candidates and recent details.
#[derive(Clone, Default)]
struct Standing {
    background: Vec<RecalledFact>,
    profile: Vec<Fact>,
}

/// How long a standing read may be reused when nothing changes, so a detail
/// whose start date arrives later is not left out for long.
const STANDING_MAX_AGE_MS: i64 = 5 * 60 * 1000;

struct CachedStanding {
    generation: u64,
    revision: u64,
    read_at: Timestamp,
    found: Standing,
}

/// Shared by every turn's reader. Saving, correcting or stopping any detail
/// moves the store's fact revision, which retires the entry; pausing clears it.
#[derive(Clone, Default)]
pub(crate) struct StandingCache(Arc<std::sync::Mutex<Option<CachedStanding>>>);

impl StandingCache {
    fn get(&self, generation: u64, revision: u64, now: Timestamp) -> Option<Standing> {
        let cached = self.0.lock().ok()?;
        cached
            .as_ref()
            .filter(|entry| {
                entry.generation == generation
                    && entry.revision == revision
                    && (0..STANDING_MAX_AGE_MS).contains(&(now.millis() - entry.read_at.millis()))
            })
            .map(|entry| entry.found.clone())
    }

    fn put(&self, generation: u64, revision: u64, read_at: Timestamp, found: Standing) {
        if let Ok(mut cached) = self.0.lock() {
            *cached = Some(CachedStanding {
                generation,
                revision,
                read_at,
                found,
            });
        }
    }

    pub(crate) fn clear(&self) {
        if let Ok(mut cached) = self.0.lock() {
            *cached = None;
        }
    }
}

struct Reader {
    semantics: Option<Arc<crate::memory_semantic::SemanticMemory>>,
    store: Arc<dyn MemoryStore>,
    /// Whose reading this is; details kept to a project are left out for others.
    viewer: crate::projects::Viewer,
    control: MemoryControl,
    epoch: u64,
    revision: u64,
    /// The last complete automatic read in this turn. A turn asks again before
    /// every model step (after each tool call) with the same question.
    last: std::sync::Mutex<Option<Reuse>>,
}

/// A finished read stays valid while the saved details and the remembering
/// setting are unchanged; any save, stop, correction or pause reads afresh.
struct Reuse {
    query: MemorySearch,
    generation: u64,
    revision: u64,
    projects: Arc<sovra_core::projects::ProjectBook>,
    context: MemoryContext,
}

/// Both recall and extraction use the same bounded lexical matching and temporal rules.
/// Callers own cancellation and the total IO deadline.
pub(crate) async fn keyword_candidates(
    store: &dyn MemoryStore,
    query: &MemorySearch,
    now: Timestamp,
) -> Result<Vec<Vec<Fact>>, MemoryError> {
    // Preserve term order for deterministic fusion while overlapping independent
    // IO. Dropping this stream also drops every in-flight read on pause/deadline.
    stream::iter(query.terms())
        .map(|term| async move {
            let hits = store.recall(query.query(term, now)).await?;
            Ok(hits
                .into_iter()
                .filter(|hit| query.accepts(&hit.fact, now))
                .map(|hit| query.as_known(hit.fact))
                .collect())
        })
        .buffered(KEYWORD_READ_CONCURRENCY)
        .try_collect()
        .await
}

pub(crate) fn reader(
    store: Option<&Arc<dyn MemoryStore>>,
    control: &MemoryControl,
    semantics: Option<Arc<crate::memory_semantic::SemanticMemory>>,
    viewer: crate::projects::Viewer,
) -> Option<Arc<dyn MemoryReader>> {
    if !control.enabled() {
        return None;
    }
    store.map(|store| {
        Arc::new(Reader {
            semantics,
            store: store.clone(),
            viewer,
            control: control.clone(),
            epoch: control.pause_epoch(),
            revision: control.recall_revision(),
            last: std::sync::Mutex::new(None),
        }) as Arc<dyn MemoryReader>
    })
}
impl Reader {
    /// The same question in the same turn, with nothing saved, stopped or
    /// corrected since, gives the same evidence: two small reads instead of a
    /// full search. Permission, setting and revision are still checked each time.
    async fn search_once(
        &self,
        query: MemorySearch,
        deadline: Instant,
    ) -> Result<MemoryContext, MemoryError> {
        let policy = self.store.memory_policy().await?;
        let revision = self.store.memory_revision().await?;
        if !policy.enabled || !self.allowed() {
            return Ok(MemoryContext::default());
        }
        let projects = self.projects().await?;
        if revision != 0
            && let Ok(last) = self.last.lock()
            && let Some(reuse) = last.as_ref()
            && reuse.query == query
            && reuse.generation == policy.generation
            && reuse.revision == revision
            && Arc::ptr_eq(&reuse.projects, &projects)
        {
            return Ok(reuse.context.clone());
        }
        let context = self.retrieve(query.clone(), deadline, true).await?;
        // A partial read is retried on the next step rather than repeated.
        if context.notice.is_none()
            && let Ok(mut last) = self.last.lock()
        {
            *last = Some(Reuse {
                query,
                generation: policy.generation,
                revision,
                projects,
                context: context.clone(),
            });
        }
        Ok(context)
    }

    async fn projects(&self) -> Result<Arc<sovra_core::projects::ProjectBook>, MemoryError> {
        self.control
            .projects()
            .book()
            .await
            .map_err(MemoryError::Backend)
    }

    fn allowed(&self) -> bool {
        self.control.enabled()
            && self.control.pause_epoch() == self.epoch
            && self.control.recall_revision() == self.revision
    }
    async fn retrieve_batch(
        &self,
        queries: Vec<MemorySearch>,
        deadline: Instant,
    ) -> Result<Vec<MemoryContext>, MemoryError> {
        let policy = self.store.memory_policy().await?;
        let revision = self.store.memory_revision().await?;
        let count = queries.len();
        if !policy.enabled || !self.allowed() {
            return Ok(vec![MemoryContext::default(); count]);
        }
        let queries_deadline = deadline - FINAL_POLICY_RESERVE;
        let contexts = stream::iter(queries)
            .map(|query| async move {
                read_before(
                    queries_deadline,
                    self.retrieve(query, queries_deadline, false),
                )
                .await
                .unwrap_or_else(|_| MemoryContext::unavailable())
            })
            .buffered(sovra_core::MAX_MEMORY_SEARCHES)
            .collect()
            .await;
        // A fast query may finish before another query observes a correction or
        // revocation. Validate the entire batch again before releasing any result.
        let final_policy = self.store.memory_policy().await?;
        if !self.allowed()
            || !final_policy.enabled
            || final_policy.generation != policy.generation
            || self.store.memory_revision().await? != revision
        {
            return Ok(vec![MemoryContext::default(); count]);
        }
        Ok(contexts)
    }
    async fn retrieve(
        &self,
        query: MemorySearch,
        deadline: Instant,
        include_background: bool,
    ) -> Result<MemoryContext, MemoryError> {
        query.validate()?;
        let policy = self.store.memory_policy().await?;
        if !policy.enabled || !self.allowed() {
            return Ok(MemoryContext::default());
        }
        let now = crate::now();
        let projects = self.projects().await?;
        let readable =
            |session: &str| crate::projects::may_recall(&projects, &self.viewer, session);
        // Whether any saved detail could be one this reader may not see.
        let separated = projects
            .all()
            .iter()
            .any(|project| !project.chats.is_empty());
        let revision = self.store.memory_revision().await?;
        let semantic = async {
            match &self.semantics {
                Some(service) => {
                    tokio::time::timeout(Duration::from_millis(900), service.search(&query, now))
                        .await
                        .map_err(|_| ())
                        .and_then(|result| result.map_err(|_| ()))
                }
                None => Ok(Vec::new()),
            }
        };
        let read_deadline = deadline - FINAL_POLICY_RESERVE - EVIDENCE_RESERVE;
        let standing = async {
            let Some(mut recent) = include_background
                .then(|| query.background_query(now))
                .flatten()
            else {
                return Ok(Standing::default());
            };
            if separated {
                recent.limit = RECENT_WITH_PROJECTS;
            }
            // Who the person is and what they said lately do not depend on the
            // question, so one read serves every turn until a detail changes.
            let shared = query.entity.is_none() && revision != 0;
            if shared
                && let Some(found) = self
                    .control
                    .standing()
                    .get(policy.generation, revision, now)
            {
                return Ok(found);
            }
            let (background, profile) = tokio::try_join!(
                self.store.recall(recent),
                self.store.profile_facts(sovra_core::MAX_PROFILE_CANDIDATES),
            )?;
            let found = Standing {
                background,
                profile,
            };
            if shared {
                self.control
                    .standing()
                    .put(policy.generation, revision, now, found.clone());
            }
            Ok(found)
        };
        // Each owned future keeps its result when a sibling fails or times out.
        // Leave a separate budget for provenance and the mandatory final policy check.
        let (lexical, semantic, sources, standing) = tokio::join!(
            read_before(
                read_deadline,
                keyword_candidates(self.store.as_ref(), &query, now)
            ),
            tokio::time::timeout_at(read_deadline, semantic),
            read_before(
                read_deadline,
                self.store.search_memory_sources(query.clone(), now)
            ),
            read_before(read_deadline, standing),
        );
        let mut context = MemoryContext::default();
        if lexical.is_err() || sources.is_err() || standing.is_err() {
            context.notice = Some("Some saved evidence could not be checked. Available evidence is included; missing results do not prove a detail was never saved.".into());
        }
        let mut legs = lexical.unwrap_or_default();
        match semantic {
            Ok(Ok(facts)) => legs.push(facts),
            Ok(Err(())) | Err(_) => {
                context.notice.get_or_insert_with(|| {
                    "Search by meaning was unavailable; matching words were still checked.".into()
                });
            }
        }
        // Reserve evidence space even when the extractor omitted the relevant detail.
        // An earlier helper reply that found nothing is not evidence; shown
        // again it was repeated instead of reading the files beside the question.
        let sources = sources
            .unwrap_or_default()
            .into_iter()
            .filter(|source| readable(&source.conversation) && !source.is_helper_absence_report());
        // A lookup may be for the question itself; the turn's own search never is.
        let asked = include_background.then_some(query.text.as_str());
        for source in sovra_core::without_repeats(sources, asked) {
            context.push_source(source);
        }
        // More than are used: details kept to another project drop out below.
        let hits = fuse_rrf(legs, FUSED);
        let Standing {
            background,
            profile,
        } = standing.unwrap_or_default();
        let background = background
            .into_iter()
            .filter(|hit| query.accepts(&hit.fact, now))
            .collect::<Vec<_>>();
        let profile = if separated {
            self.readable_profile(profile, deadline, &readable)
                .await
                .unwrap_or_default()
        } else {
            profile
        };
        let profile = sovra_core::rank_profile(profile, now);
        let mut ids = Vec::new();
        for id in hits
            .iter()
            .chain(&background)
            .map(|hit| &hit.fact)
            .chain(&profile)
            .filter_map(|fact| fact.source.clone())
        {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let evidence = read_before(
            deadline - FINAL_POLICY_RESERVE,
            self.store.memory_episodes(&ids),
        )
        .await;
        if evidence.is_err() {
            context.notice = Some("Some supporting records could not be checked. Only verified evidence is included; other saved details may exist.".into());
        }
        let evidence = evidence.unwrap_or_default();
        if ids
            .iter()
            .any(|id| !evidence.iter().any(|source| &source.id == id))
        {
            context.notice.get_or_insert_with(|| "Some saved details were omitted because their sources are unavailable or not permitted. They may still be available for review in Knowledge.".into());
        }
        // The one place a detail gets in: without its source here it is not shown.
        let evidence: Vec<Episode> = evidence
            .into_iter()
            .filter(|source| readable(&source.session_id))
            .collect();
        let known = |fact: &Fact| {
            evidence
                .iter()
                .any(|source| Some(&source.id) == fact.source.as_ref())
        };
        let hits: Vec<RecalledFact> = hits
            .into_iter()
            .filter(|hit| known(&hit.fact))
            .take(24)
            .collect();
        let background: Vec<RecalledFact> = background
            .into_iter()
            .filter(|hit| known(&hit.fact))
            .take(BACKGROUND_USED)
            .collect();
        let mut seeds = Vec::new();
        let mut deferred = Vec::new();
        for hit in hits {
            if !self.allowed() {
                return Ok(MemoryContext::default());
            }
            if seeds.len() == MAX_MEMORY_PRIMARY_ITEMS {
                deferred.push(hit.fact);
            } else if let Some(source) = evidence
                .iter()
                .find(|source| Some(&source.id) == hit.fact.source.as_ref())
                && context.push(&hit.fact, source)
            {
                seeds.push(hit.fact);
            }
        }
        // Related context is optional: a slow extra read must not discard direct matches.
        let extra_time = deadline
            .saturating_duration_since(Instant::now())
            .saturating_sub(FINAL_POLICY_RESERVE)
            .min(RELATED_DEADLINE);
        if !extra_time.is_zero()
            && let Ok(Ok(related)) =
                tokio::time::timeout(extra_time, self.related(&query, &seeds, now, &readable)).await
        {
            for (fact, source) in related {
                context.push(&fact, &source);
            }
        }
        for fact in deferred {
            if context.memories.len() == sovra_core::MAX_MEMORY_CONTEXT_ITEMS {
                break;
            }
            if !self.allowed() {
                return Ok(MemoryContext::default());
            }
            if let Some(source) = evidence
                .iter()
                .find(|source| Some(&source.id) == fact.source.as_ref())
            {
                context.push(&fact, source);
            }
        }
        // Who the person is comes before recent unrelated details; both are
        // added after the direct matches so they never crowd out the answer.
        for fact in &profile {
            if let Some(source) = evidence
                .iter()
                .find(|source| Some(&source.id) == fact.source.as_ref())
            {
                context.push_profile(fact, source);
            }
        }
        for hit in background {
            if let Some(source) = evidence
                .iter()
                .find(|source| Some(&source.id) == hit.fact.source.as_ref())
            {
                context.push_background(&hit.fact, source);
            }
        }
        let final_policy = self.store.memory_policy().await?;
        if !self.allowed()
            || !final_policy.enabled
            || final_policy.generation != policy.generation
            || self.store.memory_revision().await? != revision
        {
            return Ok(MemoryContext::default());
        }
        Ok(context)
    }

    /// "About you" holds a few details, so those kept to another project are
    /// taken out before the few are chosen.
    async fn readable_profile(
        &self,
        mut profile: Vec<Fact>,
        deadline: Instant,
        readable: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Vec<Fact>, MemoryError> {
        let mut ids: Vec<sovra_core::EpisodeId> = profile
            .iter()
            .filter_map(|fact| fact.source.clone())
            .collect();
        ids.sort_by(|a, b| a.0.cmp(&b.0));
        ids.dedup();
        let sources = read_before(
            deadline - FINAL_POLICY_RESERVE,
            self.store.memory_episodes(&ids),
        )
        .await?;
        profile.retain(|fact| {
            sources.iter().any(|source| {
                Some(&source.id) == fact.source.as_ref() && readable(&source.session_id)
            })
        });
        Ok(profile)
    }

    async fn related(
        &self,
        search: &MemorySearch,
        seeds: &[Fact],
        now: Timestamp,
        readable: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Vec<(Fact, Episode)>, MemoryError> {
        let mut candidates = Vec::new();
        for query in search.related_queries(seeds, now) {
            if !self.allowed() {
                return Ok(Vec::new());
            }
            let hits = self.store.recall(query.clone()).await?;
            candidates.extend(
                hits.into_iter()
                    .filter(|hit| {
                        search.accepts(&hit.fact, now)
                            && query
                                .entity
                                .as_ref()
                                .is_some_and(|name| hit.fact.entities.contains(name))
                    })
                    .take(query.limit)
                    .map(|hit| hit.fact),
            );
        }
        let facts = search.related_facts(seeds, candidates, now);
        let ids = facts
            .iter()
            .filter_map(|fact| fact.source.clone())
            .collect::<Vec<_>>();
        let sources = self.store.memory_episodes(&ids).await?;
        let mut related = Vec::new();
        for fact in facts {
            if !self.allowed() {
                return Ok(Vec::new());
            }
            if let Some(source) = sources.iter().find(|source| {
                Some(&source.id) == fact.source.as_ref() && readable(&source.session_id)
            }) {
                related.push((fact, source.clone()));
            }
        }
        Ok(related)
    }
}
#[async_trait::async_trait]
impl MemoryReader for Reader {
    async fn search(&self, query: MemorySearch) -> Result<MemoryContext, MemoryError> {
        if !self.allowed() {
            return Ok(MemoryContext::default());
        }
        let mut changes = self.control.subscribe();
        let mut edits = self.control.subscribe_recall();
        let deadline = Instant::now() + RECALL_DEADLINE;
        tokio::select! {
            biased;
            _ = changes.changed() => Ok(MemoryContext::default()),
            _ = edits.changed() => Ok(MemoryContext::default()),
            result = tokio::time::timeout_at(deadline, self.search_once(query, deadline)) => {
                result.unwrap_or_else(|_| Err(MemoryError::Backend("Saved details took too long to check.".into())))
            }
        }
    }

    async fn search_batch(
        &self,
        queries: Vec<MemorySearch>,
    ) -> Result<Vec<MemoryContext>, MemoryError> {
        sovra_core::validate_memory_searches(&queries)?;
        let count = queries.len();
        if !self.allowed() {
            return Ok(vec![MemoryContext::default(); count]);
        }
        let mut changes = self.control.subscribe();
        let mut edits = self.control.subscribe_recall();
        let deadline = Instant::now() + RECALL_DEADLINE;
        tokio::select! {
            biased;
            _ = changes.changed() => Ok(vec![MemoryContext::default(); count]),
            _ = edits.changed() => Ok(vec![MemoryContext::default(); count]),
            result = read_before(deadline, self.retrieve_batch(queries, deadline)) => result,
        }
    }
}

#[cfg(test)]
mod tests;
