//! What a computer tells its groups: only saved details its person ticked for
//! that group, through the same request another computer sends.
//!
//! The saved details come from a stand-in store that finds words the way the real
//! one does; `sovra-app`'s `two_computers` test asks a real store the same way.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use sovra_core::group::{AnswerChoices, FederatedSettings, GroupAnswer, WorkSettings};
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
    /// Saved projects, as the store keeps them.
    projects: Mutex<Vec<String>>,
    /// Remembering is switched off.
    off: AtomicBool,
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
            enabled: !self.off.load(Ordering::SeqCst),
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
    /// The projects. Without this nothing saved is ever read: Sovra waits until it
    /// knows what belongs to a project.
    async fn list_records(
        &self,
        kind: &str,
        offset: usize,
        _: usize,
    ) -> Result<Vec<String>, MemoryError> {
        let projects = self.projects.lock().expect("not poisoned");
        Ok(if kind == sovra_core::projects::PROJECT_RECORD {
            projects.iter().skip(offset).cloned().collect()
        } else {
            Vec::new()
        })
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

/// What a computer sends back to `from` for `question`, exactly as the other
/// computer receives it.
async fn reply(net: &Arc<Network>, from: DeviceId, to: &Computer, question: &str) -> PeerResponse {
    let handler = net
        .handlers
        .lock()
        .expect("not poisoned")
        .get(&to.device)
        .cloned()
        .expect("listening");
    handler
        .handle(
            from,
            PeerRequest::Ask {
                group: to.record().group.expect("in a group"),
                question: question.into(),
            },
        )
        .await
}

fn said(response: PeerResponse) -> Vec<String> {
    match response {
        PeerResponse::Answered { items } => items.into_iter().map(|item| item.statement).collect(),
        other => panic!("expected an answer, got {other:?}"),
    }
}

impl Computer {
    async fn tick(&self, id: &FactId, on: bool) {
        self.send(GroupCommand::SetAnswerDetail { id: id.clone(), on });
        self.wait(|event| match event {
            GroupEvent::Federated { settings, .. } => {
                (settings.details.contains(id) == on).then_some(())
            }
            _ => None,
        })
        .await;
    }

    async fn answering(&self, wanted: FederatedSettings) {
        let set = GroupCommand::SetFederated(wanted.clone());
        self.answering_after(set, wanted).await;
    }

    async fn answering_after(&self, set: GroupCommand, wanted: FederatedSettings) {
        self.send(set);
        self.wait(|event| match event {
            GroupEvent::Federated { settings, .. }
                if settings.answer == wanted.answer
                    && settings.allowed_topics == wanted.allowed_topics =>
            {
                Some(())
            }
            _ => None,
        })
        .await;
    }

    /// Waits until the screen says `details` ticked details would be used.
    async fn ready(&self, details: usize) {
        self.wait(|event| match event {
            GroupEvent::AnswerReady { ready, .. } if ready.details == details => Some(()),
            _ => None,
        })
        .await;
    }

    async fn listed(&self, search: &str) -> AnswerChoices {
        self.send(GroupCommand::ListAnswerChoices {
            search: search.into(),
            after: None,
        });
        self.wait(|event| match event {
            GroupEvent::AnswerChoices(found) => Some(*found),
            _ => None,
        })
        .await
    }
}

fn on() -> FederatedSettings {
    FederatedSettings {
        answer: true,
        ..FederatedSettings::default()
    }
}

/// Mum's family with answering on and `ticked` details ticked, asked by Dad.
async fn answering_family(
    net: &Arc<Network>,
    n: u8,
    saved: &Arc<Saved>,
    ticked: &[&FactId],
) -> (Computer, Computer) {
    let (mum, dad) = family(net, n, saved).await;
    for id in ticked {
        mum.tick(id, true).await;
    }
    mum.answering(on()).await;
    mum.ready(ticked.len()).await;
    (mum, dad)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_ticked_detail_is_answered_with_even_when_another_matches_better() {
    let net = Arc::new(Network::default());
    let saved = Saved::with(&["PURPLE HERON boiler service boiler service marker"]);
    let ticked = saved.add("The boiler man is Mr Green", None);
    let (mum, dad) = answering_family(&net, 221, &saved, &[&ticked]).await;
    let answers = dad.ask("purple heron boiler service marker").await;
    assert_eq!(
        answers
            .iter()
            .map(|a| a.statement.as_str())
            .collect::<Vec<_>>(),
        ["The boiler man is Mr Green"]
    );
    assert_eq!(answers[0].from, "Mum");

    // A question only the unticked one could answer reads exactly like one that
    // nothing could, so the asker learns nothing from the difference.
    let hidden = reply(&net, dad.device, &mum, "purple heron").await;
    assert_eq!(hidden, reply(&net, dad.device, &mum, "submarine").await);
    assert_eq!(said(hidden), Vec::<String>::new());

    // Mum sees all of it.
    mum.send(GroupCommand::Load);
    let recent = mum
        .wait(|event| match event {
            GroupEvent::Federated { recent, .. } if recent.len() == 3 => Some(recent),
            _ => None,
        })
        .await;
    assert_eq!(recent[0].question, "submarine");
    assert_eq!(recent[2].question, "purple heron boiler service marker");
    assert_eq!(
        recent.iter().map(|ask| ask.answered).collect::<Vec<_>>(),
        [0, 0, 1]
    );
    assert!(recent.iter().all(|ask| ask.asked_by == "Dad"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unticked_matches_never_crowd_out_a_ticked_one() {
    let net = Arc::new(Network::default());
    let saved = Arc::new(Saved::default());
    let ticked = saved.add("The boiler man is Mr Green", None);
    for n in 0..250 {
        saved.add(&format!("PURPLE HERON {n} boiler man boiler man"), None);
    }
    let (mum, dad) = answering_family(&net, 223, &saved, &[&ticked]).await;
    assert_eq!(
        said(reply(&net, dad.device, &mum, "who is the boiler man").await),
        ["The boiler man is Mr Green"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_detail_ticked_for_one_group_is_not_answered_to_another() {
    let net = Arc::new(Network::default());
    let saved = Arc::new(Saved::default());
    let ticked = saved.add("The marker phrase is PURPLE HERON, for the boiler", None);
    let (mum, dad) = answering_family(&net, 225, &saved, &[&ticked]).await;
    mum.send(GroupCommand::StartAnother);
    mum.wait(|event| matches!(event, GroupEvent::Loaded { group: None, .. }).then_some(()))
        .await;
    mum.send(GroupCommand::Create {
        name: "Work".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    let work = mum.roster(|state| state.name == "Work").await;
    mum.send(in_group(work.group, invite("Boss")));
    let link = mum.link().await;
    let boss = joined(&net, 227, link, 2).await;
    let set = in_group(work.group, GroupCommand::SetFederated(on()));
    mum.answering_after(set, on()).await;

    let handler = net
        .handlers
        .lock()
        .expect("not poisoned")
        .get(&mum.device)
        .cloned()
        .expect("listening");
    let to_work = handler
        .handle(
            boss.device,
            PeerRequest::Ask {
                group: work.group,
                question: "what is the marker phrase for the boiler".into(),
            },
        )
        .await;
    assert_eq!(said(to_work), Vec::<String>::new(), "Work was not ticked");
    assert_eq!(
        said(reply(&net, dad.device, &mum, "what is the marker phrase").await).len(),
        1,
        "Family still is"
    );

    // A tick says which group it is for, whatever is on screen: Work is.
    let other = saved.add("The plumber is ORANGE OTTER", None);
    mum.send(GroupCommand::In {
        group: mum.record().group.expect("Family"),
        command: Box::new(GroupCommand::SetAnswerDetail {
            id: other.clone(),
            on: true,
        }),
    });
    let mut family_has_it = false;
    for _ in 0..50 {
        family_has_it = mum.record().federated.details.contains(&other);
        if family_has_it {
            break;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    assert!(family_has_it);
    let to_work = handler
        .handle(
            boss.device,
            PeerRequest::Ask {
                group: work.group,
                question: "who is the plumber".into(),
            },
        )
        .await;
    assert_eq!(said(to_work), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_corrected_stopped_or_removed_detail_is_not_answered_with() {
    use sovra_core::MemoryStore as _;
    let net = Arc::new(Network::default());
    let saved = Arc::new(Saved::default());
    let corrected = saved.add("The dentist is Dr CRIMSON", None);
    let stopped = saved.add("The gardener is Mr COBALT", None);
    let removed = saved.add("The plumber is Ms AMBER", None);
    let (mum, dad) = answering_family(&net, 229, &saved, &[&corrected, &stopped, &removed]).await;
    let question = "who are the dentist, the gardener and the plumber";
    assert_eq!(said(reply(&net, dad.device, &mum, question).await).len(), 3);

    let new = saved
        .correct_memory(MemoryCorrection {
            target: corrected.clone(),
            text: "The dentist is Dr SCARLET".into(),
        })
        .await
        .expect("corrected");
    saved
        .stop_memory(&stopped, Timestamp(60))
        .await
        .expect("stopped");
    saved
        .remove_memory(&removed, Timestamp(60))
        .await
        .expect("removed");
    assert_eq!(
        said(reply(&net, dad.device, &mum, question).await),
        Vec::<String>::new(),
        "neither the old words nor the new ones, which nobody has ticked"
    );

    // The list shows the new words, unticked, and says why.
    let list = mum.listed("").await;
    assert_eq!(list.choices.len(), 1);
    assert_eq!(list.choices[0].id, new);
    assert!(list.choices[0].reworded);
    mum.tick(&new, true).await;
    assert_eq!(
        said(reply(&net, dad.device, &mum, question).await),
        ["The dentist is Dr SCARLET"]
    );
    assert!(
        !mum.record().federated.details.contains(&corrected),
        "the new words take the place of the old ones"
    );

    // What is no longer current can't be ticked, and a tick can be taken back.
    mum.send(GroupCommand::SetAnswerDetail {
        id: stopped.clone(),
        on: true,
    });
    let problem = mum.problem().await;
    assert!(problem.message().contains("has changed"), "{problem:?}");
    mum.tick(&new, false).await;
    assert_eq!(
        said(reply(&net, dad.device, &mum, question).await),
        Vec::<String>::new()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_never_changes_the_ticks_and_older_limits_and_the_password_filter_still_hold() {
    let net = Arc::new(Network::default());
    let saved = Arc::new(Saved::default());
    let dentist = saved.add("The dentist is Dr Patel", None);
    let plumber = saved.add("The plumber is Ms Amber", None);
    let password = saved.add(
        "The dentist portal api key is ghp_1234567890abcdefghijklmnop",
        None,
    );
    let (mum, dad) = family(&net, 231, &saved).await;
    for id in [&dentist, &password] {
        mum.tick(id, true).await;
    }
    // A screen that is behind sends other ticks along with the switch.
    mum.answering(FederatedSettings {
        details: [plumber.clone()].into(),
        ..on()
    })
    .await;
    mum.ready(1).await;
    assert_eq!(
        mum.record().federated.details,
        [dentist.clone(), password.clone()].into()
    );
    let question = "who is the dentist, who is the plumber, what is the api key";
    assert_eq!(
        said(reply(&net, dad.device, &mum, question).await),
        ["The dentist is Dr Patel"]
    );
    let list = mum.listed("").await;
    assert_eq!(
        list.choices
            .iter()
            .map(|choice| &choice.id)
            .collect::<Vec<_>>(),
        [&password, &dentist, &plumber],
        "ticked ones come first, newest on top"
    );
    assert!(!list.choices[0].said.contains("ghp_"), "{list:?}");
    assert!(list.choices[0].held_back.is_some());

    // An older record may name the only subjects that are answered.
    mum.tick(&plumber, true).await;
    mum.answering(FederatedSettings {
        allowed_topics: vec!["plumber".into()],
        ..on()
    })
    .await;
    mum.ready(1).await;
    assert_eq!(
        said(reply(&net, dad.device, &mum, question).await),
        ["The plumber is Ms Amber"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn leaving_a_group_forgets_its_ticks_and_nobody_else_ever_has_them() {
    let net = Arc::new(Network::default());
    let saved = Arc::new(Saved::default());
    let ticked = saved.add("The marker phrase is PURPLE HERON, for the boiler", None);
    let (mum, dad) = answering_family(&net, 233, &saved, &[&ticked]).await;
    assert_eq!(mum.record().federated.details, [ticked.clone()].into());
    assert_eq!(dad.ask("submarine").await, Vec::new());
    let theirs = serde_json::to_string(&dad.record()).expect("a record");
    assert!(!theirs.contains(&ticked.0) && !theirs.contains("PURPLE HERON"));

    // The only admin can't leave others behind.
    mum.send(GroupCommand::Load);
    let state = mum.roster(|state| state.people.len() == 2).await;
    let dads = state.people.values().find(|member| member.name == "Dad");
    mum.send(GroupCommand::RemovePerson {
        person: dads.expect("Dad").person,
    });
    mum.roster(|state| state.people.len() == 1).await;
    mum.send(GroupCommand::Leave);
    mum.wait(|event| matches!(event, GroupEvent::LeftGroup).then_some(()))
        .await;
    assert!(mum.record().federated.details.is_empty());
    assert_eq!(mum.record().asks, Vec::new());
    mum.send(GroupCommand::Create {
        name: "Work".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Work").await;
    assert_everything_is_off(&mum.record());
    assert!(mum.record().federated.details.is_empty());
}

/// Their switch stays on, they are told once, and it stays told.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn someone_who_had_answering_on_is_told_once_that_it_waits_for_them() {
    let net = Arc::new(Network::default());
    let saved = Saved::with(&["The dentist is Dr Patel"]);
    let (mum, _dad) = family(&net, 235, &saved).await;
    let (store, more) = (mum.store.clone(), mum.more.clone());
    mum.switch_off().await;
    store.0.lock().expect("not poisoned").federated =
        serde_json::from_str(r#"{"answer":true}"#).expect("an older record still loads");
    let mum = remembering(&net, 235, &saved, store, more);
    mum.send(GroupCommand::Load);
    let waits = |expected: bool| {
        move |event| match event {
            GroupEvent::Federated { settings, .. } => {
                (settings.answer && settings.waits_for_ticks() == expected).then_some(())
            }
            _ => None,
        }
    };
    mum.wait(waits(true)).await;
    mum.send(GroupCommand::AnswerNoticeRead);
    mum.wait(waits(false)).await;
    assert!(mum.record().federated.details_explained);
    assert!(mum.record().federated.answer);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_list_finds_details_in_the_words_the_group_would_read() {
    let net = Arc::new(Network::default());
    let saved = Arc::new(Saved::default());
    let old = saved.add("User's dentist is Dr Patel", None);
    for n in 0..70 {
        saved.add(&format!("User likes song number {n}"), None);
    }
    let (mum, _dad) = family(&net, 237, &saved).await;
    let first = mum.listed("").await;
    assert_eq!(first.choices.len(), 30);
    assert_eq!(first.choices[0].said, "Mum likes song number 69");
    mum.send(GroupCommand::ListAnswerChoices {
        search: String::new(),
        after: first.next.clone(),
    });
    let second = mum
        .wait(|event| match event {
            GroupEvent::AnswerChoices(found) => Some(*found),
            _ => None,
        })
        .await;
    assert!(second.further);
    assert_eq!(second.choices[0].said, "Mum likes song number 39");

    // "Mum" is not in the saved words, and the two others are not side by side.
    let found = mum.listed("patel mum's dentist").await;
    assert_eq!(
        found
            .choices
            .iter()
            .map(|choice| &choice.id)
            .collect::<Vec<_>>(),
        [&old]
    );
    assert_eq!(found.choices[0].said, "Mum's dentist is Dr Patel");
    assert_eq!(mum.listed("submarine").await.choices, Vec::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_was_said_in_a_project_stays_there_even_when_it_is_ticked() {
    let net = Arc::new(Network::default());
    let saved = Arc::new(Saved::default());
    let in_project = saved.add("The kitchen budget is PURPLE HERON", None);
    let outside = saved.add("The kitchen fitter is Mr Green", None);
    saved.projects.lock().expect("not poisoned").push(
        r#"{"id":"p1","revision":1,"name":"Kitchen","chats":["chat-episode:1"],"created_at":1,"updated_at":1}"#
            .into(),
    );
    let (mum, dad) = family(&net, 239, &saved).await;
    mum.tick(&in_project, true).await;
    mum.tick(&outside, true).await;
    mum.answering(on()).await;
    mum.ready(1).await;
    assert_eq!(
        said(
            reply(
                &net,
                dad.device,
                &mum,
                "what is the kitchen budget and who is the fitter"
            )
            .await
        ),
        ["The kitchen fitter is Mr Green"]
    );
    let list = mum.listed("budget").await;
    assert_eq!(
        list.choices[0].held_back,
        Some(sovra_core::group::HeldBack::Project)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_answered_while_remembering_is_off() {
    let net = Arc::new(Network::default());
    let saved = Arc::new(Saved::default());
    let ticked = saved.add("The boiler man is Mr Green", None);
    let (mum, dad) = answering_family(&net, 241, &saved, &[&ticked]).await;
    let question = "who is the boiler man";
    assert_eq!(said(reply(&net, dad.device, &mum, question).await).len(), 1);
    saved.off.store(true, Ordering::SeqCst);
    assert_eq!(
        said(reply(&net, dad.device, &mum, question).await),
        Vec::<String>::new()
    );
    assert!(mum.record().federated.details.contains(&ticked));
}
