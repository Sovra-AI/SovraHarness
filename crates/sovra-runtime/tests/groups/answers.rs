//! What a computer tells its groups: only saved details its person ticked for
//! that group, through the same request another computer sends.
//!
//! The saved details come from a stand-in store that finds words the way the real
//! one does; `sovra-app`'s `two_computers` test asks a real store the same way.

use std::sync::atomic::{AtomicU64, Ordering};

use sovra_core::group::{FederatedSettings, GroupAnswer, WorkSettings};
use sovra_core::{
    Episode, EpisodeId, EpisodeKind, Fact, FactId, MemoryCandidate, MemoryClaim, MemoryCorrection,
    MemoryError, MemoryExtractedChunk, MemoryInput, MemoryJob, MemoryListQuery, MemoryPage,
    MemoryPolicy, NewEpisode, NewFact, RecallQuery, RecalledFact, Timestamp,
};

use super::*;

/// The details one test computer has saved.
#[derive(Default)]
struct Saved {
    facts: Mutex<Vec<Fact>>,
    revision: AtomicU64,
}

fn unused<T>() -> Result<T, MemoryError> {
    Err(MemoryError::Backend("not used in these tests".into()))
}

fn current(fact: &Fact) -> bool {
    fact.is_current()
}

impl Saved {
    fn with(details: &[&str]) -> Arc<Self> {
        let saved = Arc::new(Self::default());
        for detail in details {
            saved.add(detail, None);
        }
        saved
    }

    fn add(&self, text: &str, replaces: Option<FactId>) -> FactId {
        let mut facts = self.facts.lock().expect("not poisoned");
        let n = facts.len() + 1;
        let id = FactId(format!("fact:{n}"));
        facts.push(Fact {
            id: id.clone(),
            content: text.to_owned(),
            entities: vec!["user".into()],
            source: Some(EpisodeId(format!("episode:{n}"))),
            replaces,
            extraction: None,
            created_at: Timestamp(i64::try_from(n).expect("small")),
            valid_at: None,
            invalid_at: None,
            expired_at: None,
            stopped_at: None,
        });
        drop(facts);
        self.revision.fetch_add(1, Ordering::SeqCst);
        id
    }

    fn change(&self, id: &FactId, change: impl FnOnce(&mut Fact)) {
        let mut facts = self.facts.lock().expect("not poisoned");
        change(
            facts
                .iter_mut()
                .find(|fact| &fact.id == id)
                .expect("a saved detail"),
        );
        drop(facts);
        self.revision.fetch_add(1, Ordering::SeqCst);
    }

    fn factory(self: &Arc<Self>) -> sovra_runtime::MemoryFactory {
        let saved = self.clone();
        Box::new(move || {
            Box::pin(async move { Ok(saved as Arc<dyn sovra_core::MemoryStore>) })
                as sovra_runtime::MemoryStoreFuture
        })
    }
}

#[async_trait::async_trait]
impl sovra_core::MemoryStore for Saved {
    async fn health(&self) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn memory_policy(&self) -> Result<MemoryPolicy, MemoryError> {
        Ok(MemoryPolicy {
            enabled: true,
            generation: 0,
        })
    }
    async fn set_memory_enabled(&self, _: bool) -> Result<MemoryPolicy, MemoryError> {
        self.memory_policy().await
    }
    async fn memory_revision(&self) -> Result<u64, MemoryError> {
        Ok(self.revision.load(Ordering::SeqCst) + 1)
    }
    /// Each detail was noted in its own words: a detail whose source does not say it
    /// is never used.
    async fn memory_episodes(&self, ids: &[EpisodeId]) -> Result<Vec<Episode>, MemoryError> {
        Ok(self
            .facts
            .lock()
            .expect("not poisoned")
            .iter()
            .filter_map(|fact| {
                let id = fact.source.clone().filter(|id| ids.contains(id))?;
                Some(Episode {
                    session_id: format!("chat-{}", id.0),
                    id,
                    kind: EpisodeKind::Note,
                    content: fact.content.clone(),
                    occurred_at: Timestamp(1),
                })
            })
            .collect())
    }
    async fn recall(&self, query: RecallQuery) -> Result<Vec<RecalledFact>, MemoryError> {
        let word = query.text.unwrap_or_default().to_lowercase();
        Ok(self
            .facts
            .lock()
            .expect("not poisoned")
            .iter()
            .filter(|fact| current(fact) && fact.content.to_lowercase().contains(&word))
            .take(query.limit)
            .map(|fact| RecalledFact {
                fact: fact.clone(),
                score: 1.0,
            })
            .collect())
    }
    async fn memory_fact(&self, id: &FactId) -> Result<Fact, MemoryError> {
        self.facts
            .lock()
            .expect("not poisoned")
            .iter()
            .find(|fact| &fact.id == id)
            .cloned()
            .ok_or_else(|| MemoryError::NotFound(id.0.clone()))
    }
    async fn list_memories(&self, query: MemoryListQuery) -> Result<MemoryPage, MemoryError> {
        query.validate()?;
        let word = query.search.to_lowercase();
        let mut facts: Vec<Fact> = self
            .facts
            .lock()
            .expect("not poisoned")
            .iter()
            .filter(|fact| current(fact) && fact.content.to_lowercase().contains(&word))
            .filter(|fact| {
                query
                    .before
                    .as_ref()
                    .is_none_or(|before| fact.created_at < before.created_at)
            })
            .cloned()
            .collect();
        facts.sort_by_key(|fact| std::cmp::Reverse(fact.created_at));
        let more = facts.len() > query.limit;
        facts.truncate(query.limit);
        Ok(MemoryPage {
            next: facts
                .last()
                .filter(|_| more)
                .map(|fact| sovra_core::MemoryCursor {
                    created_at: fact.created_at,
                    id: fact.id.clone(),
                }),
            facts,
            ..MemoryPage::default()
        })
    }
    async fn correct_memory(&self, correction: MemoryCorrection) -> Result<FactId, MemoryError> {
        self.change(&correction.target, |fact| {
            fact.invalid_at = Some(Timestamp(50));
            fact.expired_at = Some(Timestamp(50));
        });
        Ok(self.add(&correction.text, Some(correction.target)))
    }
    async fn stop_memory(&self, id: &FactId, at: Timestamp) -> Result<(), MemoryError> {
        self.change(id, |fact| fact.stopped_at = Some(at));
        Ok(())
    }
    async fn remove_memory(&self, id: &FactId, at: Timestamp) -> Result<(), MemoryError> {
        self.stop_memory(id, at).await
    }
    async fn claim_memory(&self, _: Timestamp) -> Result<Option<MemoryClaim>, MemoryError> {
        Ok(None)
    }
    /// No projects. Without this nothing saved is ever read: Sovra waits until it
    /// knows what belongs to a project.
    async fn list_records(
        &self,
        _: &str,
        _: usize,
        _: usize,
    ) -> Result<Vec<String>, MemoryError> {
        Ok(Vec::new())
    }
    async fn recent_episodes(&self, _: &str, _: usize) -> Result<Vec<Episode>, MemoryError> {
        Ok(Vec::new())
    }
    async fn enqueue_memory(&self, _: MemoryInput) -> Result<EpisodeId, MemoryError> {
        unused()
    }
    async fn save_memory_extraction(
        &self,
        _: &MemoryClaim,
        _: &MemoryExtractedChunk,
        _: Timestamp,
    ) -> Result<(), MemoryError> {
        unused()
    }
    async fn complete_memory(
        &self,
        _: &MemoryClaim,
        _: Vec<MemoryCandidate>,
        _: &str,
        _: Timestamp,
    ) -> Result<Vec<FactId>, MemoryError> {
        unused()
    }
    async fn fail_memory(&self, _: &MemoryClaim, _: &str, _: Timestamp) -> Result<(), MemoryError> {
        unused()
    }
    async fn memory_job(&self, _: &EpisodeId) -> Result<MemoryJob, MemoryError> {
        unused()
    }
    async fn record_episode(&self, _: NewEpisode) -> Result<EpisodeId, MemoryError> {
        unused()
    }
    async fn episode(&self, _: &EpisodeId) -> Result<Episode, MemoryError> {
        unused()
    }
    async fn save_fact(&self, _: NewFact) -> Result<FactId, MemoryError> {
        unused()
    }
    async fn invalidate_fact(&self, _: &FactId, _: Timestamp) -> Result<(), MemoryError> {
        unused()
    }
}

/// A computer with `saved` details, holding the group records in `store` and `more`.
fn remembering(
    net: &Arc<Network>,
    n: u8,
    saved: &Arc<Saved>,
    store: Arc<MemoryStore>,
    more: Arc<MemoryStores>,
) -> Computer {
    Computer::open_remembering(net, n, None, store, None, more, Some(saved.factory()))
}

impl Computer {
    /// What comes back when this computer's person asks their group `question`.
    async fn ask(&self, question: &str) -> Vec<GroupAnswer> {
        self.send(GroupCommand::AskGroup {
            question: question.into(),
        });
        self.wait(|event| match event {
            GroupEvent::Answers { answers, .. } => Some(answers),
            _ => None,
        })
        .await
    }

    /// Asks again and again for a while, and returns everything that ever came back.
    /// Reading saved details starts a moment after the computer does, so one early
    /// question with no answer proves nothing.
    async fn ask_for_a_while(&self, question: &str) -> Vec<String> {
        let mut heard = Vec::new();
        for _ in 0..8 {
            heard.extend(
                self.ask(question)
                    .await
                    .into_iter()
                    .map(|answer| answer.statement),
            );
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        heard
    }
}

/// Mum's family group with Dad in it. Mum's computer has `saved` details.
async fn family(net: &Arc<Network>, n: u8, saved: &Arc<Saved>) -> (Computer, Computer) {
    let mum = remembering(net, n, saved, Arc::default(), Arc::default());
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    mum.send(invite("Dad"));
    let link = mum.link().await;
    let dad = joined(net, n + 1, link, 2).await;
    (mum, dad)
}

/// Everything a group can be given, switched on.
async fn switch_everything_on(computer: &Computer) {
    computer.send(GroupCommand::SetFederated(FederatedSettings {
        answer: true,
        ask: true,
        ..FederatedSettings::default()
    }));
    computer.send(GroupCommand::SetWork(WorkSettings {
        help_others: true,
        use_group: true,
    }));
    computer.send(GroupCommand::SetTrainingHelp(true));
    computer
        .wait(|event| matches!(event, GroupEvent::TrainingHelp(true)).then_some(()))
        .await;
}

fn assert_everything_is_off(record: &GroupRecord) {
    assert!(!record.federated.answer, "answering starts off");
    assert!(!record.federated.ask, "asking starts off");
    assert_eq!(
        record.work,
        WorkSettings::default(),
        "lending and borrowing start off"
    );
    assert!(!record.help_train, "training help starts off");
}

impl Computer {
    fn record(&self) -> GroupRecord {
        self.store.0.lock().expect("not poisoned").clone()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_made_after_leaving_another_starts_with_everything_off() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 211);
    mum.send(GroupCommand::Create {
        name: "Work".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Work").await;
    switch_everything_on(&mum).await;
    mum.send(GroupCommand::Leave);
    mum.wait(|event| matches!(event, GroupEvent::LeftGroup).then_some(()))
        .await;
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    assert_everything_is_off(&mum.record());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_joined_after_leaving_another_starts_with_everything_off() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 213).await;
    let dad = Computer::start(&net, 214);
    dad.send(GroupCommand::Create {
        name: "Work".into(),
        your_name: "David".into(),
        computer_name: "Office PC".into(),
    });
    dad.roster(|state| state.name == "Work").await;
    switch_everything_on(&dad).await;
    dad.send(GroupCommand::Leave);
    dad.wait(|event| matches!(event, GroupEvent::LeftGroup).then_some(()))
        .await;
    mum.send(invite("Dad"));
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Office PC".into(),
    });
    dad.roster(|state| state.name == "Family").await;
    assert_everything_is_off(&dad.record());
}

/// A Sovra from before this change left the switches on in the empty record.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_made_over_what_an_older_sovra_left_behind_starts_with_everything_off() {
    let net = Arc::new(Network::default());
    let store = Arc::new(MemoryStore::default());
    {
        let mut record = store.0.lock().expect("not poisoned");
        record.federated = serde_json::from_str(r#"{"answer":true,"ask":true}"#).expect("old");
        record.work = WorkSettings {
            help_others: true,
            use_group: true,
        };
        record.help_train = true;
    }
    let mum = Computer::start_full(&net, 215, None, store);
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    assert_everything_is_off(&mum.record());
}

/// Someone who had answering on before this change: it answered from everything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn answering_left_on_by_an_older_sovra_answers_nothing_until_something_is_ticked() {
    let net = Arc::new(Network::default());
    let saved = Saved::with(&["The marker phrase is PURPLE HERON, for the boiler"]);
    let (mum, dad) = family(&net, 217, &saved).await;
    let (store, more) = (mum.store.clone(), mum.more.clone());
    mum.switch_off().await;
    store.0.lock().expect("not poisoned").federated =
        serde_json::from_str(r#"{"answer":true,"ask":false,"redact_secrets":true}"#)
            .expect("an older record still loads");
    let mum = remembering(&net, 217, &saved, store, more);
    mum.roster(|state| state.people.len() == 2).await;
    assert_eq!(
        dad.ask_for_a_while("what is the marker phrase for the boiler")
            .await,
        Vec::<String>::new()
    );
}
