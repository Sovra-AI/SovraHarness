//! Answering a group's questions from saved details its person ticked for it.
//!
//! [`AnswerMemory`] is the only way groups reach saved details, and it has no
//! search: an answer starts from the identities ticked for the one group that
//! asked, reads exactly those, and ranks what it read (`answers_from_ticked`).
//! Listing details to tick is for this computer's own screen and goes nowhere else.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use sovra_core::group::{
    AnswerChoice, AnswerChoices, AnswerReady, AnswerSearch, AskRecord, ContentHash, DeviceId,
    FederatedSettings, GroupEvent, GroupId, GroupProblem, PeerResponse, Refusal, Space,
    TickProblem, answers_from_ticked, check_ask, log_ask, still_current, wording_for_group,
};
use sovra_core::swarm::audit;
use sovra_core::swarm::ledger::AuditEvent;
use sovra_core::{
    EpisodeId, Fact, FactId, MemoryContext, MemoryCursor, MemoryError, MemoryListQuery,
    MemoryStore, Timestamp,
};
use tokio::sync::watch;
use tokio::time::timeout;

use super::{ASK_TIMEOUT, Groups, not_in_that_group, now};
use crate::projects::{Viewer, may_recall};
use crate::remembering::{MemoryControl, Selection};

/// How many details the list shows at a time.
const LISTED: usize = 30;
/// How many pages of saved details one look through them reads at most. A search
/// that finds little goes on from there with **Show more**.
const PAGES_READ: usize = 20;
/// How long a look through them may take before the list says it did not work.
const LIST_TIMEOUT: Duration = Duration::from_secs(10);

/// This computer's saved details, as far as groups may reach them.
#[derive(Clone)]
pub(crate) struct AnswerMemory {
    store: Arc<dyn MemoryStore>,
    control: MemoryControl,
}

/// Everything that can change how many ticked details would be used.
pub(super) struct Changes {
    edits: watch::Receiver<u64>,
    pauses: watch::Receiver<Selection>,
}

impl Changes {
    /// Waits for the next one; `false` when there will be none.
    pub(super) async fn next(&mut self) -> bool {
        tokio::select! {
            edited = self.edits.changed() => edited.is_ok(),
            paused = self.pauses.changed() => paused.is_ok(),
        }
    }
}

/// What can be seen of some details: where they were said decides it.
struct Seen {
    fact: Fact,
    /// Said in a project, where it stays.
    in_project: bool,
}

impl AnswerMemory {
    pub(crate) fn new(store: Arc<dyn MemoryStore>, control: MemoryControl) -> Self {
        Self { store, control }
    }

    /// Tells when a saved detail is corrected, stopped or removed by hand, and when
    /// remembering is paused or goes on.
    pub(super) fn changes(&self) -> Changes {
        Changes {
            edits: self.control.subscribe_recall(),
            pauses: self.control.subscribe(),
        }
    }

    fn paused(&self) -> bool {
        !self.control.enabled()
    }

    /// Takes out the details that are no longer current, and those whose source may
    /// not be used or does not say them, as for the person's own chats. Says which of
    /// the rest belong to a project.
    async fn seen(&self, facts: Vec<Fact>, at: Timestamp) -> Result<Vec<Seen>, MemoryError> {
        let facts: Vec<Fact> = facts
            .into_iter()
            .filter(|fact| still_current(fact, at))
            .collect();
        let mut sources: Vec<EpisodeId> = facts
            .iter()
            .filter_map(|fact| fact.source.clone())
            .collect();
        sources.sort_by(|a, b| a.0.cmp(&b.0));
        sources.dedup();
        let sources = self.store.memory_episodes(&sources).await?;
        let projects = self
            .control
            .projects()
            .book()
            .await
            .map_err(MemoryError::Backend)?;
        Ok(facts
            .into_iter()
            .filter_map(|fact| {
                let source = sources
                    .iter()
                    .find(|source| MemoryContext::supports(&fact, source))?;
                let in_project = !may_recall(&projects, &Viewer::Outside, &source.session_id);
                Some(Seen { fact, in_project })
            })
            .collect())
    }

    /// Exactly the details in `ids` that could be said to a group now. Nothing at all
    /// while remembering is off, or when something was corrected, stopped or removed
    /// during the read: an answer is never made from what was true a moment ago.
    async fn usable(&self, ids: &BTreeSet<FactId>) -> Result<Vec<Fact>, MemoryError> {
        if ids.is_empty() || self.paused() {
            return Ok(Vec::new());
        }
        let (epoch, edits) = (self.control.pause_epoch(), self.control.recall_revision());
        let policy = self.store.memory_policy().await?;
        if !policy.enabled {
            return Ok(Vec::new());
        }
        let revoked = self.store.memory_revocation_revision().await?;
        let ids: Vec<FactId> = ids.iter().cloned().collect();
        let facts = self.store.memory_facts(&ids).await?;
        let seen = self.seen(facts, now()).await?;
        let policy_after = self.store.memory_policy().await?;
        if self.paused()
            || self.control.pause_epoch() != epoch
            || self.control.recall_revision() != edits
            || !policy_after.enabled
            || policy_after.generation != policy.generation
            || self.store.memory_revocation_revision().await? != revoked
        {
            return Ok(Vec::new());
        }
        Ok(seen
            .into_iter()
            .filter(|seen| !seen.in_project)
            .map(|seen| seen.fact)
            .collect())
    }

    /// One screenful of details to tick. The first has the ticked ones on top.
    async fn choices(
        &self,
        group: GroupId,
        owner: &str,
        settings: &FederatedSettings,
        search: String,
        after: Option<MemoryCursor>,
    ) -> Result<AnswerChoices, MemoryError> {
        let wanted = AnswerSearch::new(&search);
        let further = after.is_some();
        let listed = |seen: Vec<Seen>| {
            seen.into_iter()
                .map(|seen| AnswerChoice::of(&seen.fact, owner, settings, seen.in_project))
                .filter(|choice| !choice.said.is_empty() && wanted.matches(&choice.said))
                .collect::<Vec<_>>()
        };
        let mut choices = Vec::new();
        if !further && !settings.details.is_empty() {
            let ids: Vec<FactId> = settings.details.iter().cloned().collect();
            let mut ticked = self
                .seen(self.store.memory_facts(&ids).await?, now())
                .await?;
            ticked.sort_by_key(|seen| std::cmp::Reverse(seen.fact.created_at));
            choices = listed(ticked);
        }
        let first = choices.len();
        let mut next = after;
        for _ in 0..PAGES_READ {
            let page = self
                .store
                .list_memories(MemoryListQuery {
                    search: wanted.saved_word(owner).to_owned(),
                    before: next.take(),
                    limit: LISTED,
                    with_overview: false,
                    ..MemoryListQuery::default()
                })
                .await?;
            let unticked = page
                .facts
                .into_iter()
                .filter(|fact| !settings.details.contains(&fact.id))
                .collect();
            choices.extend(listed(self.seen(unticked, now()).await?));
            next = page.next;
            if next.is_none() || choices.len() >= first + LISTED {
                break;
            }
        }
        Ok(AnswerChoices {
            group,
            search,
            choices,
            next,
            further,
            failed: false,
        })
    }
}

fn no_details() -> GroupProblem {
    GroupProblem::Other("Sovra couldn't open your saved details just now. Try again.".into())
}

impl Groups {
    /// Answering side: looks a member's question up in the details ticked for this
    /// group, if the owner turned answering on, and logs what was asked. Nothing that
    /// goes back tells the asker that other details exist: a question only an
    /// unticked one could answer reads the same as one about nothing at all.
    pub(super) async fn answer(&self, from: DeviceId, question: &str) -> PeerResponse {
        let refused = PeerResponse::Refused {
            reason: Refusal::NotAnswering,
        };
        let Some(question) = check_ask(question) else {
            return PeerResponse::Refused {
                reason: Refusal::Malformed,
            };
        };
        let (group, owner, asked_by, computer, asker, lane, ticked) = {
            let mut inner = self.inner.lock().await;
            let Some(roster) = inner.roster.clone() else {
                return refused;
            };
            let asker = roster.owner_of(&from).map(|member| member.person);
            let lane = Space::Group.lane(&roster.group);
            let reads = roster
                .role_of(&from)
                .is_some_and(sovra_core::group::Role::reads);
            if !inner.record.federated.answer || !reads || !inner.limiter.allow(from, now()) {
                return refused;
            }
            let me = self.me();
            let name_of = |device: &DeviceId| roster.owner_of(device).map(|m| m.name.clone());
            let computer = roster
                .owner_of(&from)
                .and_then(|member| member.devices.get(&from))
                .map(|entry| entry.name.clone())
                .unwrap_or_default();
            (
                roster.group,
                name_of(&me).unwrap_or_default(),
                name_of(&from).unwrap_or_default(),
                computer,
                asker,
                lane,
                inner.record.federated.details.clone(),
            )
        };
        let facts = match self.knowledge.answer_memory() {
            Some(memory) => match timeout(ASK_TIMEOUT, memory.usable(&ticked)).await {
                Ok(Ok(facts)) => facts,
                Ok(Err(error)) => {
                    tracing::debug!(%error, "ticked details could not be read for a group");
                    Vec::new()
                }
                Err(_) => Vec::new(),
            },
            None => Vec::new(),
        };
        let (items, settings, recent) = {
            let mut inner = self.inner.lock().await;
            // The person may have left, switched answering off, taken a tick back or
            // removed the asker while the details were read. What holds now decides.
            let still_asks = inner.roster.as_ref().is_some_and(|roster| {
                roster.group == group
                    && roster
                        .role_of(&from)
                        .is_some_and(sovra_core::group::Role::reads)
            });
            if !still_asks || !inner.record.federated.answer {
                return refused;
            }
            let items =
                answers_from_ticked(&question, &facts, &owner, &inner.record.federated, now());
            // Every memory that leaves for someone else's helpers is on the record.
            if let Some(asker) = asker {
                for item in &items {
                    self.record_audit(
                        &mut inner,
                        AuditEvent::Read {
                            item: ContentHash::of(item.statement.as_bytes()),
                            department: audit::lane_department(&lane),
                            person: asker,
                            helper: Some(format!("{asked_by}'s helpers")),
                        },
                    );
                }
            }
            log_ask(
                &mut inner.asks,
                AskRecord {
                    asked_by,
                    computer,
                    question,
                    answered: items.len(),
                    at: now(),
                },
            );
            let asks_snapshot = inner.asks.clone();
            inner.record.asks = asks_snapshot;
            self.persist(&inner).await;
            (items, inner.record.federated.clone(), inner.asks.clone())
        };
        self.emit(GroupEvent::Federated { settings, recent }).await;
        if !items.is_empty() && asker.is_some() {
            self.publish_audit().await;
        }
        PeerResponse::Answered { items }
    }

    /// The answering and asking switches, from a screen here or a paired phone.
    /// Ticks are kept as they are.
    pub(super) async fn set_federated(&self, wanted: FederatedSettings) {
        {
            let mut inner = self.inner.lock().await;
            inner.record.federated.switch(wanted);
            self.persist(&inner).await;
        }
        self.publish_answering().await;
    }

    /// Tells the screen the choices for this group and what could be answered.
    pub(super) async fn publish_answering(&self) {
        let (settings, recent) = {
            let inner = self.inner.lock().await;
            (inner.record.federated.clone(), inner.asks.clone())
        };
        self.emit(GroupEvent::Federated { settings, recent }).await;
        self.publish_answer_ready().await;
    }

    /// How many ticked details could be answered with right now; `None` when that
    /// could not be read.
    pub(super) async fn answer_ready(&self) -> Option<(GroupId, AnswerReady)> {
        let (group, owner, settings) = self.answering_for().await?;
        let memory = self.knowledge.answer_memory();
        let paused = memory.as_ref().is_some_and(AnswerMemory::paused);
        let facts = match memory {
            Some(memory) if !settings.details.is_empty() => {
                timeout(ASK_TIMEOUT, memory.usable(&settings.details))
                    .await
                    .ok()?
                    .ok()?
            }
            _ => Vec::new(),
        };
        let details = facts
            .iter()
            .filter(|fact| wording_for_group(&fact.content, &owner, &settings).is_ok())
            .count();
        Some((group, AnswerReady { details, paused }))
    }

    pub(super) async fn publish_answer_ready(&self) {
        // Only the group on screen is told; the others are asked when shown.
        if !self.shown.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        if let Some((group, ready)) = self.answer_ready().await {
            self.emit(GroupEvent::AnswerReady { group, ready }).await;
        }
    }

    /// This group, the name its members know this computer's person by, and what was
    /// chosen for it.
    async fn answering_for(&self) -> Option<(GroupId, String, FederatedSettings)> {
        let inner = self.inner.lock().await;
        let roster = inner.roster.as_ref()?;
        let owner = roster
            .owner_of(&self.me())
            .map(|member| member.name.clone())
            .unwrap_or_default();
        Some((roster.group, owner, inner.record.federated.clone()))
    }

    pub(super) async fn list_answer_choices(&self, search: String, after: Option<MemoryCursor>) {
        let Some((group, owner, settings)) = self.answering_for().await else {
            return;
        };
        let further = after.is_some();
        let found = match self.knowledge.answer_memory() {
            Some(memory) => {
                let looking = memory.choices(group, &owner, &settings, search.clone(), after);
                match timeout(LIST_TIMEOUT, looking).await {
                    Ok(Ok(found)) => Some(found),
                    Ok(Err(error)) => {
                        tracing::warn!(%error, "saved details could not be listed");
                        None
                    }
                    Err(_) => {
                        tracing::warn!("listing saved details took too long");
                        None
                    }
                }
            }
            None => None,
        };
        let found = found.unwrap_or_else(|| AnswerChoices {
            group,
            search,
            choices: Vec::new(),
            next: None,
            further,
            failed: true,
        });
        self.emit(GroupEvent::AnswerChoices(Box::new(found))).await;
        self.publish_answer_ready().await;
    }

    /// Ticks or unticks one detail for this group. Taking a tick back never depends
    /// on reading the detail, so it always works.
    pub(super) async fn set_answer_detail(&self, id: FactId, on: bool) {
        let result = if on {
            self.tick_answer_detail(id).await
        } else {
            let mut inner = self.inner.lock().await;
            inner.record.federated.details.remove(&id);
            self.persist(&inner).await;
            Ok(())
        };
        if let Err(problem) = result {
            self.emit(GroupEvent::Problem(problem)).await;
        }
        self.publish_answering().await;
    }

    async fn tick_answer_detail(&self, id: FactId) -> Result<(), GroupProblem> {
        let Some((group, _, settings)) = self.answering_for().await else {
            return Err(not_in_that_group());
        };
        let memory = self.knowledge.answer_memory().ok_or_else(no_details)?;
        let mut wanted = settings.details.clone();
        wanted.insert(id.clone());
        // One more than a full list may be asked for here, so in two parts.
        let mut found = Vec::new();
        let ids: Vec<FactId> = wanted.iter().cloned().collect();
        for part in ids.chunks(sovra_core::MAX_RECALL_RESULTS) {
            let read = timeout(ASK_TIMEOUT, memory.store.memory_facts(part)).await;
            found.extend(read.map_err(|_| no_details())?.map_err(|_| no_details())?);
        }
        let at = now();
        let current: BTreeSet<&FactId> = found
            .iter()
            .filter(|fact| still_current(fact, at))
            .map(|fact| &fact.id)
            .collect();
        let gone: BTreeSet<FactId> = wanted
            .iter()
            .filter(|id| !current.contains(id))
            .cloned()
            .collect();
        let fact = found
            .iter()
            .find(|fact| fact.id == id)
            .ok_or_else(|| GroupProblem::Other(TickProblem::Changed.message()))?;
        let mut inner = self.inner.lock().await;
        if inner.record.group != Some(group) {
            return Err(not_in_that_group());
        }
        inner
            .record
            .federated
            .tick(fact, &gone, at)
            .map_err(|problem| GroupProblem::Other(problem.message()))?;
        self.persist(&inner).await;
        Ok(())
    }

    /// They know now that answering waits for their ticks.
    pub(super) async fn answer_notice_read(&self) {
        {
            let mut inner = self.inner.lock().await;
            inner.record.federated.details_explained = true;
            self.persist(&inner).await;
        }
        self.publish_answering().await;
    }
}
