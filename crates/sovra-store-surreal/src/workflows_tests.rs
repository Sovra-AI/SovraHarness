//! The workflow port against a real store on disk.
//!
//! The first six tests are the ones the core's in-memory store passes
//! (`sovra-core/src/workflows/store.rs`), run here against the embedded engine
//! in a scratch folder. Where the core's test builds a damaged journal by hand,
//! the test here damages the stored rows behind the adapter's back and reads
//! them through the port. The rest cover what only a real store can get wrong:
//! racing writers, reopening, the database's own types, size limits, a folder
//! written before workflows existed, and what is written to the log.
//!
//! The scratch folder comes from `std::env::temp_dir()`. Where that is kept in
//! memory, set `TMPDIR` to a folder on a real disk.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sovra_core::connection_catalogue::CatalogueKind;
use sovra_core::group::ContentHash;
use sovra_core::workflows::{
    ActedFrom, ActionCatalogue, ActionName, ActionSpec, Answer, AskKind, AskStep, Asked, Assumed,
    Assumption, Choice, ConnectionKind, Covered, Definition, DoStep, DueTimer, EditorOnly, Effect,
    EffectClass, Expiry, Input, InputSpec, JournalEntry, JournalHead, LimitHit, Limits, Lost,
    MAX_RESULT_BYTES, NotDone, Number, Occurrence, OnExpiry, OpenWait, Outcome, Phrase, Reference,
    RunEnding, RunEvent, RunId, RunIndex, RunListing, RunState, RunSummary, SCHEMA_VERSION, Shape,
    StandIn, StartClaim, StartedBy, Step, StepId, StepPath, StepPlanned, StopReason, StopStep,
    Template, TimerRef, TimerSet, TriggerEventId, UndoDeclaration, UndoSource, UndoStarted, Value,
    WaitFor, WaitId, WaitOpened, WaitStep, When, WhenExpired, Who, WorkflowError, WorkflowId,
    WorkflowStore, Would, WouldAsk, WouldDo, WouldEnd, WouldStep, WouldWait, fold, next,
    repeat_key, start, start_trial, undo_key, wake_at,
};
use sovra_core::{MemoryError, MemoryStore, NewFact, Timestamp};
use tokio::time::Instant;

use super::{MAX_ENTRY_BYTES, MAX_NAME_BYTES, StoreConfig, SurrealStore};

/// How long to wait for a store that was just dropped to let go of its folder.
const RELEASE_WAIT: Duration = Duration::from_secs(60);

/// A scratch folder that is removed when the test ends, passing or not.
pub(crate) struct Folder(PathBuf);

impl Folder {
    pub(crate) fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let directory = std::env::temp_dir().join(format!(
            "sovra-workflows-{label}-{}-{unique}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).expect("create the scratch folder");
        Self(directory)
    }

    pub(crate) fn store(&self) -> PathBuf {
        self.0.join("store")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// Opens the store the way the desktop does. Only "this folder is still held"
/// is waited out: the engine lets go a moment after the last handle is dropped.
pub(crate) async fn open(directory: &Path) -> SurrealStore {
    let give_up = Instant::now() + RELEASE_WAIT;
    loop {
        match SurrealStore::open(StoreConfig::on_disk(directory)).await {
            Err(MemoryError::Unavailable(text))
                if text.contains("already locked") && Instant::now() < give_up =>
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            opened => return opened.expect("the store opens"),
        }
    }
}

fn words(text: &str) -> Phrase {
    Phrase::Words(text.to_owned())
}

fn text_inputs<const N: usize>(names: [&str; N]) -> BTreeMap<String, InputSpec> {
    names
        .into_iter()
        .map(|name| (name.to_owned(), InputSpec::required(Shape::Text)))
        .collect()
}

/// An action that stays on this computer, changes nothing and takes nothing.
fn bare(name: &str, sentence: &str, touches: &str) -> ActionSpec {
    ActionSpec {
        name: ActionName::from(name),
        sentence: vec![words(sentence)],
        touches: touches.to_owned(),
        sends_to: None,
        connection: None,
        inputs: BTreeMap::new(),
        output: BTreeMap::new(),
        declared_class: Some(EffectClass::Reads),
        stricter: Vec::new(),
        undo: None,
    }
}

/// Made-up actions, as in the core's own tests: one that is safe to repeat and
/// stays here, and one that is final and leaves this computer.
pub(crate) fn catalogue() -> ActionCatalogue {
    ActionCatalogue::new([
        ActionSpec {
            inputs: text_inputs(["message"]),
            declared_class: Some(EffectClass::RepeatSafe),
            ..bare(
                "notify.show",
                "show a notification",
                "notifications on this computer",
            )
        },
        ActionSpec {
            sends_to: Some("people you message on WhatsApp".to_owned()),
            connection: Some(ConnectionKind(CatalogueKind::WhatsApp)),
            inputs: text_inputs(["text", "to"]),
            declared_class: Some(EffectClass::Final),
            ..bare(
                "message.send",
                "send a message",
                "messages in your WhatsApp",
            )
        },
    ])
}

fn fixed(text: &str) -> Input {
    Input::Value(Value::text(text))
}

/// An approval called "ask" directly before one step called "only".
pub(crate) fn asked_first(action: &str) -> Definition {
    let inputs: &[(&str, &str)] = match action {
        "notify.show" => &[("message", "Hello")],
        "message.send" => &[("text", "Hello"), ("to", "Family")],
        _ => &[],
    };
    Definition {
        schema_version: SCHEMA_VERSION,
        id: WorkflowId::from("one-step"),
        title: "One step".to_owned(),
        description: String::new(),
        when: When::ByHand,
        steps: vec![
            Step::AskMeFirst(AskStep {
                id: StepId::from("ask"),
                question: Template::plain("Go ahead?"),
                answer: AskKind::Approval,
                who: vec![Who::Me],
                expires_after_ms: 600_000,
                on_expiry: OnExpiry::Refuse,
            }),
            Step::Do(DoStep {
                id: StepId::from("only"),
                action: ActionName::from(action),
                connection: catalogue()
                    .get(&ActionName::from(action))
                    .and_then(|spec| spec.connection),
                inputs: inputs
                    .iter()
                    .map(|(name, value)| ((*name).to_owned(), fixed(value)))
                    .collect(),
            }),
        ],
        limits: Limits::starter(),
        editor: EditorOnly::default(),
    }
}

/// A question, a step, a ten-minute wait and a stop: a run that passes through
/// every part of the index.
pub(crate) fn question_then_timer() -> Definition {
    let mut definition = asked_first("notify.show");
    definition.id = WorkflowId::from("ask-do-wait");
    definition.steps.push(Step::Wait(WaitStep {
        id: StepId::from("pause"),
        wait: WaitFor::Duration { ms: 600_000 },
    }));
    definition.steps.push(Step::Stop(StopStep {
        id: StepId::from("done"),
        message: Template::plain("All done."),
    }));
    definition
}

/// The entry that starts `run`, as its first driver writes it.
pub(crate) fn first_entry(
    definition: &Definition,
    run: &str,
    trigger: &TriggerEventId,
    owner: u64,
    at: i64,
) -> JournalEntry {
    let started = start(
        definition,
        &catalogue(),
        RunId::from(run),
        trigger.clone(),
        BTreeMap::new(),
        StartedBy::ByHand {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            chat: None,
        },
    )
    .expect("the checker lets this workflow start");
    RunState::default().entry(owner, Timestamp(at), started)
}

fn index_of(entries: &[JournalEntry]) -> RunIndex {
    RunIndex::of(&fold(entries))
}

/// Starts `run` in the store and returns its first entry.
pub(crate) async fn begin(
    store: &SurrealStore,
    definition: &Definition,
    run: &str,
    trigger: &TriggerEventId,
    owner: u64,
    at: i64,
) -> JournalEntry {
    let first = first_entry(definition, run, trigger, owner, at);
    let claim = store
        .start_run(
            &definition.id,
            trigger,
            &RunId::from(run),
            first.clone(),
            index_of(std::slice::from_ref(&first)),
        )
        .await
        .expect("the run starts");
    assert_eq!(claim, StartClaim::Started);
    first
}

/// What a driver does with every entry: check it, then write it with the index
/// of the state it leads to.
pub(crate) async fn write(
    store: &SurrealStore,
    run: &RunId,
    owner: u64,
    at: i64,
    event: RunEvent,
) -> Result<(), WorkflowError> {
    let mut state = store.load(run).await?.state()?;
    let line = state.entry(owner, Timestamp(at), event);
    state.apply(&line)?;
    store.append(run, line, RunIndex::of(&state)).await
}

pub(crate) async fn state_of(store: &SurrealStore, run: &RunId) -> RunState {
    store
        .load(run)
        .await
        .expect("the run loads")
        .state()
        .expect("the journal is sound")
}

/// Every run of `workflow` the store lists, read seven at a time, each page
/// carried on from the last run of the one before.
pub(crate) async fn listed(store: &SurrealStore, workflow: &WorkflowId) -> Vec<RunListing> {
    let mut runs: Vec<RunListing> = Vec::new();
    loop {
        let before = runs.last().map(RunListing::cursor);
        let page = store
            .list_runs(workflow, 7, before.as_ref())
            .await
            .expect("a page of runs");
        if page.is_empty() {
            return runs;
        }
        runs.extend(page);
    }
}

/// The store's index for one run, as the index questions answer it: whether
/// it is going, its questions, its timers, and what the list of runs says.
pub(crate) async fn stored_index(store: &SurrealStore, run: &RunId) -> RunIndex {
    let in_progress = store
        .runs_in_progress()
        .await
        .expect("runs in progress")
        .iter()
        .any(|(found, _)| found == run);
    let workflow: Option<String> = store
        .db
        .query("SELECT VALUE workflow FROM ONLY type::record('workflow_run', [$run]);")
        .bind(("run", run.as_str().to_owned()))
        .await
        .expect("the run's row is read")
        .take(0)
        .expect("the run's workflow is read");
    let listing = match workflow {
        Some(workflow) => listed(store, &WorkflowId::new(workflow))
            .await
            .into_iter()
            .find(|listing| listing.run == *run),
        None => None,
    };
    if let Some(listing) = &listing {
        assert_eq!(listing.in_progress, in_progress, "{run}");
    }
    let waits = store
        .open_waits()
        .await
        .expect("open questions")
        .into_iter()
        .filter(|open| open.run == *run)
        .map(|open| open.wait)
        .collect();
    let timers = store
        .due_timers(Timestamp(i64::MAX))
        .await
        .expect("timers")
        .into_iter()
        .filter(|due| due.run == *run)
        .map(|due| (due.timer, due.due_at))
        .collect();
    RunIndex {
        in_progress,
        waits,
        timers,
        trial: listing.as_ref().is_some_and(|listing| listing.trial),
        trigger: listing.as_ref().map(|listing| listing.trigger.clone()),
        started_by: listing
            .as_ref()
            .and_then(|listing| listing.started_by.clone()),
        started_at: listing.as_ref().map(|listing| listing.started_at),
        ended_at: listing.as_ref().and_then(|listing| listing.ended_at),
        summary: listing.map_or(RunSummary::NotStarted, |listing| listing.summary),
    }
}

/// Replaces what is stored for one entry, behind the adapter's back.
async fn overwrite_entry(store: &SurrealStore, run: &RunId, position: i64, entry: &JournalEntry) {
    store
        .db
        .query("UPDATE type::record('workflow_entry', [$run, $position]) SET json = $json;")
        .bind(("run", run.as_str().to_owned()))
        .bind(("position", position))
        .bind((
            "json",
            serde_json::to_string(entry).expect("an entry is JSON"),
        ))
        .await
        .expect("the row is rewritten")
        .check()
        .expect("the row is rewritten");
}

pub(crate) async fn remove_entry(store: &SurrealStore, run: &RunId, position: i64) {
    store
        .db
        .query("DELETE type::record('workflow_entry', [$run, $position]);")
        .bind(("run", run.as_str().to_owned()))
        .bind(("position", position))
        .await
        .expect("the row is removed")
        .check()
        .expect("the row is removed");
}

async fn table_names(store: &SurrealStore) -> BTreeSet<String> {
    let tables: Option<surrealdb::types::Object> = store
        .db
        .query("INFO FOR DB;")
        .await
        .expect("the database describes itself")
        .take("tables")
        .expect("the tables are listed");
    tables
        .expect("a database has tables")
        .keys()
        .cloned()
        .collect()
}

/// A journal of three entries in the store, the last two each a take-over.
async fn three_entries(store: &SurrealStore, run: &str) -> Vec<JournalEntry> {
    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::by_hand(&format!("press-{run}"));
    let mut entries = vec![begin(store, &definition, run, &trigger, 1, 1_000).await];
    for (owner, at) in [(2, 2_000), (3, 3_000)] {
        let next = fold(&entries).entry(owner, Timestamp(at), RunEvent::Resumed);
        entries.push(next.clone());
        store
            .append(&RunId::from(run), next, index_of(&entries))
            .await
            .expect("the take-over is written");
    }
    entries
}

#[tokio::test]
async fn one_event_starts_at_most_one_run() {
    let folder = Folder::new("one-event");
    let store = open(&folder.store()).await;
    let definition = asked_first("message.send");
    let trigger = TriggerEventId::new("mail:msg-77");
    let owner = store.next_owner().await.unwrap();

    let mut claims = Vec::new();
    // The same email, delivered three times.
    for delivery in ["run-a", "run-b", "run-c"] {
        let first = first_entry(&definition, delivery, &trigger, owner, 1_000);
        let index = index_of(std::slice::from_ref(&first));
        claims.push(
            store
                .start_run(
                    &definition.id,
                    &trigger,
                    &RunId::from(delivery),
                    first,
                    index,
                )
                .await
                .unwrap(),
        );
    }
    let earlier = StartClaim::AlreadyUsed {
        run: RunId::from("run-a"),
    };
    assert_eq!(claims, [StartClaim::Started, earlier.clone(), earlier]);
    assert_eq!(
        store.runs_in_progress().await.unwrap(),
        [(RunId::from("run-a"), definition.id.clone())]
    );
    assert_eq!(
        store
            .runs_started_since(&definition.id, Timestamp(0))
            .await
            .unwrap(),
        1
    );
    // The refused deliveries wrote nothing at all.
    for refused in ["run-b", "run-c"] {
        assert_eq!(
            store.load(&RunId::from(refused)).await,
            Err(WorkflowError::NotFound(refused.to_owned()))
        );
    }

    // Another event is another run.
    let other = TriggerEventId::new("mail:msg-78");
    let first = first_entry(&definition, "run-d", &other, owner, 2_000);
    let index = index_of(std::slice::from_ref(&first));
    let claim = store
        .start_run(&definition.id, &other, &RunId::from("run-d"), first, index)
        .await
        .unwrap();
    assert_eq!(claim, StartClaim::Started);
    assert_eq!(
        store
            .runs_started_since(&definition.id, Timestamp(0))
            .await
            .unwrap(),
        2
    );
}

#[tokio::test]
async fn a_driver_runs_against_the_port_and_a_waiting_run_is_only_rows() {
    let folder = Folder::new("driver");
    let store = open(&folder.store()).await;
    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::by_hand("press-1");
    let run = RunId::from("run-1");
    let owner = store.next_owner().await.unwrap();
    begin(&store, &definition, "run-1", &trigger, owner, 1_000).await;

    let state = state_of(&store, &run).await;
    let effects = next(&state, &definition, Timestamp(1_000)).unwrap();
    let [Effect::OpenWait { wait }] = effects.as_slice() else {
        panic!("expected one question, got {effects:?}");
    };
    write(
        &store,
        &run,
        owner,
        1_000,
        RunEvent::WaitOpened(wait.clone()),
    )
    .await
    .unwrap();

    // The question is found without reading any journal.
    assert_eq!(
        store.open_waits().await.unwrap(),
        [OpenWait {
            run: run.clone(),
            workflow: definition.id.clone(),
            wait: wait.clone(),
        }]
    );
    let expires = wait.expires_at().unwrap();
    assert_eq!(
        store.due_timers(Timestamp(expires.0 - 1)).await.unwrap(),
        []
    );
    assert_eq!(
        store.due_timers(expires).await.unwrap(),
        [DueTimer {
            run: run.clone(),
            timer: TimerRef::Wait {
                wait: wait.wait.clone()
            },
            due_at: expires,
        }]
    );

    // An answer closes it, in the journal and in the index together.
    write(
        &store,
        &run,
        owner,
        2_000,
        RunEvent::WaitAnswered {
            wait: wait.wait.clone(),
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            answer: Answer::Yes,
            content: wait.content,
        },
    )
    .await
    .unwrap();
    assert_eq!(store.open_waits().await.unwrap(), []);
    assert_eq!(store.due_timers(expires).await.unwrap(), []);

    // An entry numbered for a place that is already taken is refused.
    let stored = store.load(&run).await.unwrap();
    let state = stored.state().unwrap();
    let mut again = state.entry(owner, Timestamp(2_500), RunEvent::Resumed);
    again.seq = 1;
    assert_eq!(
        store.append(&run, again, RunIndex::of(&state)).await,
        Err(WorkflowError::Conflict {
            expected: 1,
            found: 3
        })
    );
    // So is one with the right number that does not follow the last entry.
    let mut unchained = state.entry(owner, Timestamp(2_500), RunEvent::Resumed);
    unchained.prev = stored.entries[0].prev;
    assert_eq!(
        store.append(&run, unchained, RunIndex::of(&state)).await,
        Err(WorkflowError::Conflict {
            expected: 3,
            found: 3
        })
    );
    // And one that names another run.
    let mut foreign = state.entry(owner, Timestamp(2_500), RunEvent::Resumed);
    foreign.run = RunId::from("run-2");
    assert_eq!(
        store.append(&run, foreign, RunIndex::of(&state)).await,
        Err(WorkflowError::WrongRun)
    );
    // None of the three wrote anything.
    assert_eq!(store.load(&run).await.unwrap(), stored);

    // A newer driver takes over, and the old one can no longer write.
    let newer = store.next_owner().await.unwrap();
    assert!(newer > owner);
    let mut state = state;
    let taken = state.entry(newer, Timestamp(3_000), RunEvent::Resumed);
    state.apply(&taken).unwrap();
    store
        .append(&run, taken, RunIndex::of(&state))
        .await
        .unwrap();
    let late = state.entry(owner, Timestamp(3_500), RunEvent::Resumed);
    assert_eq!(
        store.append(&run, late, RunIndex::of(&state)).await,
        Err(WorkflowError::StaleOwner)
    );
    assert_eq!(
        store.load(&RunId::from("nowhere")).await,
        Err(WorkflowError::NotFound("nowhere".to_owned()))
    );
    let lost = state.entry(newer, Timestamp(3_500), RunEvent::Resumed);
    assert_eq!(
        store
            .append(&RunId::from("nowhere"), lost, RunIndex::of(&state))
            .await,
        Err(WorkflowError::NotFound("nowhere".to_owned()))
    );
}

/// The store looks at the owner on every entry it holds, and so does the fold,
/// so after an entry that did not fit the two still name the same owner.
#[tokio::test]
async fn the_fold_and_the_store_name_the_same_owner_after_an_entry_that_did_not_fit() {
    let folder = Folder::new("same-owner");
    let store = open(&folder.store()).await;
    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::by_hand("press-1");
    let run = RunId::from("run-1");
    let old = store.next_owner().await.unwrap();
    begin(&store, &definition, "run-1", &trigger, old, 1_000).await;

    // A newer driver's first entry does not fit: it closes a question nobody
    // asked. A store decides nothing, so it is in the journal.
    let newer = store.next_owner().await.unwrap();
    let mut state = state_of(&store, &run).await;
    let odd = state.entry(
        newer,
        Timestamp(2_000),
        RunEvent::WaitExpired {
            wait: WaitId::question(&StepId::from("nowhere"), 1),
        },
    );
    assert_eq!(state.apply(&odd), Err(WorkflowError::UnknownWait));
    store.append(&run, odd, RunIndex::of(&state)).await.unwrap();

    let state = state_of(&store, &run).await;
    assert_eq!(state.rejected().len(), 1);
    assert_eq!(state.owner(), newer);
    // Both now shut the old driver out.
    let late = state.entry(old, Timestamp(3_000), RunEvent::Resumed);
    assert_eq!(state.check(&late), Err(WorkflowError::StaleOwner));
    assert_eq!(
        store.append(&run, late, RunIndex::of(&state)).await,
        Err(WorkflowError::StaleOwner)
    );
    // And both let the newer one write on.
    let effects = next(&state, &definition, Timestamp(3_000)).unwrap();
    let [Effect::OpenWait { wait }] = effects.as_slice() else {
        panic!("expected one question, got {effects:?}");
    };
    let mut state = state;
    let asked = state.entry(newer, Timestamp(3_000), RunEvent::WaitOpened(wait.clone()));
    state.apply(&asked).unwrap();
    store
        .append(&run, asked, RunIndex::of(&state))
        .await
        .unwrap();
    assert_eq!(state.owner(), newer);
    assert_eq!(state_of(&store, &run).await.owner(), newer);
}

#[tokio::test]
async fn a_journal_that_lost_an_entry_is_not_carried_on() {
    let folder = Folder::new("lost-entry");
    let store = open(&folder.store()).await;

    // Whole, it reads back and ends where its head says.
    let entries = three_entries(&store, "whole").await;
    let whole = store.load(&RunId::from("whole")).await.unwrap();
    assert_eq!(whole.entries, entries);
    assert_eq!(whole.state().unwrap().position(), 3);
    assert_eq!(whole.state().unwrap().journal_head(), whole.head);
    assert_eq!(
        whole.head,
        JournalHead {
            count: 3,
            last: Some(entries[2].hash()),
        }
    );

    // The log was cut short behind the store's back.
    three_entries(&store, "cut").await;
    remove_entry(&store, &RunId::from("cut"), 2).await;
    assert_eq!(
        store.load(&RunId::from("cut")).await.unwrap().state(),
        Err(WorkflowError::JournalCutShort {
            recorded: 3,
            found: 2
        })
    );
    // An entry went missing from the middle.
    three_entries(&store, "holed").await;
    remove_entry(&store, &RunId::from("holed"), 1).await;
    assert_eq!(
        store.load(&RunId::from("holed")).await.unwrap().state(),
        Err(WorkflowError::JournalGap {
            expected: 1,
            found: 2
        })
    );
    // The same entry twice is damage too, and is called what it is.
    let entries = three_entries(&store, "doubled").await;
    remove_entry(&store, &RunId::from("doubled"), 2).await;
    overwrite_entry(&store, &RunId::from("doubled"), 1, &entries[0]).await;
    assert_eq!(
        store.load(&RunId::from("doubled")).await.unwrap().state(),
        Err(WorkflowError::JournalRepeat {
            expected: 1,
            found: 0
        })
    );
    // Nothing more is written to a journal whose record no longer matches it:
    // a driver stops at the damage, and the next entry it would have built
    // from the head is refused by the fold before it reaches the store.
    assert_eq!(
        write(&store, &RunId::from("cut"), 3, 4_000, RunEvent::Resumed).await,
        Err(WorkflowError::JournalCutShort {
            recorded: 3,
            found: 2
        })
    );
}

/// Whoever has read a run already asks only for what came after, and gets it
/// in order with where the whole journal ends.
#[tokio::test]
async fn the_end_of_a_journal_is_read_by_itself() {
    let folder = Folder::new("read-on");
    let store = open(&folder.store()).await;
    // More than ten, so that an order by letters would show, and another run
    // whose entries must not come along.
    let run = RunId::from("read-on");
    three_entries(&store, "read-on").await;
    three_entries(&store, "read-on-too").await;
    for number in 0..10 {
        write(&store, &run, 4 + number, 5_000, RunEvent::Resumed)
            .await
            .unwrap();
    }
    let whole = store.load(&run).await.unwrap();
    assert_eq!(whole.entries.len(), 13);
    for from in 0..=whole.entries.len() {
        let end = store
            .load_from(&run, u64::try_from(from).unwrap())
            .await
            .unwrap();
        assert_eq!(end.entries, whole.entries[from..], "from {from}");
        assert_eq!(end.head, whole.head);
    }
    // Past the end there is nothing, and the end is where it was.
    let end = store.load_from(&run, 99).await.unwrap();
    assert_eq!((end.entries.len(), end.head), (0, whole.head));
    assert_eq!(
        store.load_from(&RunId::from("nobody"), 1).await,
        Err(WorkflowError::NotFound("nobody".to_owned()))
    );
}

#[tokio::test]
async fn a_journal_that_was_changed_does_not_match_its_chain_or_its_head() {
    let folder = Folder::new("changed");
    let store = open(&folder.store()).await;
    let load = |run: &'static str| {
        let store = store.clone();
        async move { store.load(&RunId::from(run)).await.unwrap().state() }
    };

    // An entry in the middle was rewritten: the entry after it no longer
    // follows it.
    let entries = three_entries(&store, "middle").await;
    let mut rewritten = entries[1].clone();
    rewritten.at = Timestamp(2_001);
    overwrite_entry(&store, &RunId::from("middle"), 1, &rewritten).await;
    assert_eq!(
        load("middle").await,
        Err(WorkflowError::JournalChanged { at: 2 })
    );
    // The last entry was rewritten. No entry follows it, and the head the
    // store keeps apart is what shows it.
    let entries = three_entries(&store, "last").await;
    let mut rewritten = entries[2].clone();
    rewritten.at = Timestamp(3_001);
    overwrite_entry(&store, &RunId::from("last"), 2, &rewritten).await;
    assert_eq!(
        load("last").await,
        Err(WorkflowError::JournalChanged { at: 2 })
    );
    // An entry was put in from another run's journal, numbered and chained to
    // pass.
    let entries = three_entries(&store, "foreign").await;
    let mut foreign = entries[1].clone();
    foreign.run = RunId::from("run-2");
    overwrite_entry(&store, &RunId::from("foreign"), 1, &foreign).await;
    assert_eq!(
        load("foreign").await,
        Err(WorkflowError::JournalWrongRun { at: 1 })
    );
    // The entries of another run, whole, under this run's head.
    let entries = three_entries(&store, "swapped").await;
    let mut other = Vec::new();
    for entry in &entries {
        let mut copy = fold(&other).entry(entry.owner, entry.at, entry.event.clone());
        copy.at = Timestamp(entry.at.0 + 1);
        other.push(copy);
    }
    assert!(fold(&other).damage().is_none());
    for (position, entry) in (0..).zip(&other) {
        overwrite_entry(&store, &RunId::from("swapped"), position, entry).await;
    }
    assert_eq!(
        load("swapped").await,
        Err(WorkflowError::JournalChanged { at: 2 })
    );
    // The head itself was moved back by one, with its entry still there.
    let entries = three_entries(&store, "head").await;
    store
        .db
        .query("UPDATE type::record('workflow_run', ['head']) SET count = 2, last = $last;")
        .bind(("last", entries[1].hash().to_hex()))
        .await
        .unwrap()
        .check()
        .unwrap();
    assert_eq!(
        load("head").await,
        Err(WorkflowError::JournalCutShort {
            recorded: 2,
            found: 3
        })
    );
    // Untouched, it reads back.
    three_entries(&store, "untouched").await;
    assert_eq!(load("untouched").await.unwrap().position(), 3);
}

/// A driver over the real store, for tests: it does what `next` says and
/// writes only what the fold accepts.
struct Driver<'a> {
    store: &'a SurrealStore,
    definition: Definition,
    run: RunId,
    owner: u64,
    now: i64,
}

impl Driver<'_> {
    async fn state(&self) -> RunState {
        state_of(self.store, &self.run).await
    }

    async fn write(&self, event: RunEvent) {
        write(self.store, &self.run, self.owner, self.now, event)
            .await
            .expect("the entry is accepted and written");
    }

    /// Asks what to do and writes down the entry each effect starts with.
    async fn act(&self) -> Vec<Effect> {
        let effects = next(&self.state().await, &self.definition, Timestamp(self.now)).unwrap();
        for effect in &effects {
            self.write(effect.event()).await;
        }
        effects
    }

    async fn open_wait(&self) -> WaitOpened {
        match self.act().await.as_slice() {
            [Effect::OpenWait { wait }] => wait.clone(),
            other => panic!("expected one question, got {other:?}"),
        }
    }

    async fn run_step(&self) -> StepPlanned {
        match self.act().await.as_slice() {
            [Effect::RunStep { planned }] => planned.clone(),
            other => panic!("expected one step to run, got {other:?}"),
        }
    }

    async fn answer(&self, wait: &WaitOpened, answer: Answer) {
        self.write(RunEvent::WaitAnswered {
            wait: wait.wait.clone(),
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            answer,
            content: wait.content,
        })
        .await;
    }

    /// The timers the store holds for this run, which must be the run's index
    /// and must wake it exactly when `wake_at` says.
    async fn timers(&self) -> Vec<(TimerRef, Timestamp)> {
        let state = self.state().await;
        let stored = stored_index(self.store, &self.run).await;
        assert_eq!(stored, RunIndex::of(&state));
        let earliest = stored.timers.iter().map(|(_, due)| *due).min();
        assert_eq!(earliest, wake_at(&state, &self.definition));
        // Nothing is due a moment before the earliest, and it is due then.
        if let Some(earliest) = earliest {
            let before = self
                .store
                .due_timers(Timestamp(earliest.0 - 1))
                .await
                .unwrap();
            assert!(before.iter().all(|due| due.run != self.run));
            let then = self.store.due_timers(earliest).await.unwrap();
            assert!(then.iter().any(|due| due.run == self.run));
        }
        stored.timers
    }
}

/// The index is all a store has to decide when to bring a run back, so it
/// holds every moment `wake_at` can name.
#[tokio::test]
async fn the_index_holds_every_moment_the_run_must_be_looked_at() {
    let folder = Folder::new("index");
    let store = open(&folder.store()).await;
    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::by_hand("press-1");
    begin(&store, &definition, "run-1", &trigger, 1, 1_000).await;
    let mut driver = Driver {
        store: &store,
        definition,
        run: RunId::from("run-1"),
        owner: 1,
        now: 1_000,
    };

    // Nothing has happened yet: only the run's own time limit.
    let run_ends = Timestamp(1_000 + 86_400_000);
    assert_eq!(driver.timers().await, [(TimerRef::RunTime, run_ends)]);

    // A question: its limit and the run's.
    let wait = driver.open_wait().await;
    assert_eq!(
        driver.timers().await,
        [
            (
                TimerRef::Wait {
                    wait: wait.wait.clone()
                },
                Timestamp(601_000)
            ),
            (TimerRef::RunTime, run_ends),
        ]
    );
    driver.now = 2_000;
    driver.answer(&wait, Answer::Yes).await;
    // A running action: the moment it is given up on, and the run's limit.
    let planned = driver.run_step().await;
    assert_eq!(
        driver.timers().await,
        [
            (
                TimerRef::StepDeadline {
                    step: planned.step.clone(),
                    occurrence: planned.occurrence.clone(),
                    attempt: 1,
                },
                Timestamp(62_000)
            ),
            (TimerRef::RunTime, run_ends),
        ]
    );
    // A finished run waits for nothing.
    driver
        .write(RunEvent::finished(&planned, Value::record([])))
        .await;
    assert!(matches!(
        driver.act().await.as_slice(),
        [Effect::Finish { .. }]
    ));
    assert_eq!(driver.timers().await, []);
    assert_eq!(store.runs_in_progress().await.unwrap(), []);
}

/// One of every kind of entry, each holding what a database would be most
/// likely to change: exact numbers, values left out and values written as
/// null, lists inside groups, letters outside ASCII, and characters that need
/// escaping.
pub(crate) fn one_of_every_kind(run: &RunId, definition: &Definition) -> Vec<RunEvent> {
    let Step::Do(only) = &definition.steps[1] else {
        panic!("the second step is the action");
    };
    let step = only.id.clone();
    let trigger = TriggerEventId::new("mail:msg-\u{1F4E7}-77");
    let started = start(
        definition,
        &catalogue(),
        run.clone(),
        trigger.clone(),
        BTreeMap::from([
            (
                "amount".to_owned(),
                Value::Number(Number::parse("499.50").expect("a number")),
            ),
            (
                "tiny".to_owned(),
                Value::Number(Number::parse("-0.000000000000000001").expect("a number")),
            ),
            (
                "huge".to_owned(),
                Value::Number(Number::parse("79228162514264337593543950335").expect("a number")),
            ),
            ("whole".to_owned(), Value::number(9_007_199_254_740_993)),
            ("nothing".to_owned(), Value::text("")),
            ("null word".to_owned(), Value::text("null")),
        ]),
        StartedBy::AtATime {
            due_at: Timestamp(i64::MIN),
            held: None,
        },
    )
    .expect("the checker lets this workflow start");
    let nested = Value::record([
        (
            "rows",
            Value::List(vec![
                Value::record([
                    ("z", Value::YesNo(false)),
                    ("a", Value::YesNo(true)),
                    ("é", Value::text("naïve café ☕ 日本語")),
                ]),
                Value::List(vec![]),
                Value::record([]),
            ]),
        ),
        (
            "awkward",
            Value::text("quote \" backslash \\ newline \n tab \t nul \0 bell \u{7} end"),
        ),
        ("", Value::text("an empty name")),
    ]);
    let path = StepPath(vec![step.clone()]);
    let undo = UndoDeclaration {
        action: ActionName::from("mail.move_back"),
        inputs: BTreeMap::from([
            (
                "subject".to_owned(),
                UndoSource::Input("subject".to_owned()),
            ),
            (
                "label".to_owned(),
                UndoSource::Result(vec!["moved".to_owned(), "to".to_owned()]),
            ),
        ]),
    };
    let ask = WaitId::question(&StepId::from("ask"), 1);
    let planned = StepPlanned {
        step: step.clone(),
        path: path.clone(),
        occurrence: Occurrence::default(),
        attempt: 1,
        key: repeat_key(&definition.id, &trigger, &path, &Occurrence::default(), 0),
        action: ActionName::from("mail.move"),
        connection: Some(ConnectionKind(CatalogueKind::Google)),
        inputs: BTreeMap::from([("subject".to_owned(), nested.clone())]),
        class: EffectClass::CanBeUndone,
        leaves_computer: true,
        undo: Some(undo.clone()),
        approved_by: Some(ask.clone()),
        deadline: Timestamp(i64::MAX),
    };
    // The same try with everything that can be left out left out, and inside
    // a repeat, which is written only when it is not empty.
    let bare = StepPlanned {
        occurrence: Occurrence(vec![0, u32::MAX]),
        connection: None,
        inputs: BTreeMap::new(),
        undo: None,
        approved_by: None,
        ..planned.clone()
    };
    let hash = definition.hash();
    let question = WaitOpened::new(
        run,
        hash,
        ask.clone(),
        Asked::Question {
            text: "Pay \"Acme\" 499.5?".to_owned(),
            answer: AskKind::Choice {
                options: vec!["Yes".to_owned(), "Später".to_owned()],
            },
        },
        vec![
            Who::Me,
            Who::Person {
                name: "Sam".to_owned(),
            },
        ],
        Some(Expiry {
            at: Timestamp(5),
            then: WhenExpired::AskSomeoneElse,
        }),
        Some(Covered::of(&planned)),
    );
    let trouble = WaitOpened::new(
        run,
        hash,
        WaitId::trouble(&step, 2),
        Asked::CannotTell {
            action: ActionName::from("mail.move"),
            why: Lost::EarlierTry {
                reason: "It timed out.".to_owned(),
            },
            choices: vec![Choice::TryAgain, Choice::CarryOn, Choice::LeaveIt],
        },
        vec![Who::Me],
        None,
        None,
    );
    vec![
        started,
        RunEvent::Resumed,
        RunEvent::StepPlanned(planned.clone()),
        RunEvent::StepPlanned(bare),
        RunEvent::finished(&planned, nested.clone()),
        RunEvent::failed(&planned, "It said \"no\".\n"),
        RunEvent::unknown(&planned, ""),
        RunEvent::refused_by_gate(&planned, "Not allowed: ½ ≠ ¼"),
        RunEvent::WaitOpened(question.clone()),
        RunEvent::WaitOpened(trouble.clone()),
        RunEvent::WaitAnswered {
            wait: ask.clone(),
            by: Who::Person {
                name: "Sam".to_owned(),
            },
            from: ActedFrom::phone("Sam's phone – هاتف"),
            answer: Answer::Form {
                values: BTreeMap::from([("amount".to_owned(), nested.clone())]),
            },
            content: question.content,
        },
        RunEvent::WaitAnswered {
            wait: trouble.wait,
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            answer: Answer::Decision {
                choice: Choice::LeaveIt,
            },
            content: ContentHash::of(b"shown"),
        },
        RunEvent::WaitExpired { wait: ask },
        RunEvent::TimerSet(TimerSet {
            step: step.clone(),
            occurrence: Occurrence(vec![3]),
            due_at: Timestamp(-1),
            cut_short: true,
        }),
        RunEvent::TimerFired {
            step: step.clone(),
            occurrence: Occurrence::default(),
        },
        RunEvent::UndoStarted(UndoStarted {
            step: step.clone(),
            occurrence: Occurrence::default(),
            key: undo_key(&definition.id, &trigger, &path, &Occurrence::default()),
            action: undo.action,
            inputs: BTreeMap::from([("subject".to_owned(), Value::number(-12))]),
        }),
        RunEvent::UndoFinished {
            step: step.clone(),
            occurrence: Occurrence::default(),
        },
        RunEvent::UndoFailed {
            step: step.clone(),
            occurrence: Occurrence(vec![1]),
            reason: "The file is gone.".to_owned(),
        },
        RunEvent::LimitReached {
            limit: LimitHit::CallsPerAction {
                action: ActionName::from("mail.move"),
            },
        },
        RunEvent::Stopped {
            by: Who::Person {
                name: "Sam".to_owned(),
            },
            from: ActedFrom::phone("Sam's phone – هاتف"),
        },
        RunEvent::Finished {
            outcome: Outcome::Stopped {
                why: StopReason::Limit {
                    limit: LimitHit::Wait { step },
                },
            },
        },
        RunEvent::Finished {
            outcome: Outcome::WorkflowGone,
        },
    ]
    .into_iter()
    .chain(what_only_a_trial_writes(run, definition, &planned, &nested))
    .collect()
}

/// The entries only a trial run writes, and a trial's own first and last
/// entry: the mark in `started`, each shape of `would`, a question cut short
/// and the two ways a trial's ending is saved.
fn what_only_a_trial_writes(
    run: &RunId,
    definition: &Definition,
    planned: &StepPlanned,
    nested: &Value,
) -> Vec<RunEvent> {
    let step = planned.step.clone();
    let tried = start_trial(
        definition,
        &catalogue(),
        run.clone(),
        "press-\u{1F4E7}-1",
        BTreeMap::from([("amount".to_owned(), nested.clone())]),
        Who::Person {
            name: "Sam".to_owned(),
        },
        ActedFrom::phone("Sam's phone"),
    )
    .expect("the checker lets this workflow be tried");
    assert!(
        matches!(&tried, RunEvent::Started { trial: Some(facts), .. } if !facts.actions.is_empty())
    );
    let ask = WaitId::question(&StepId::from("ask"), 1);
    let stand_in = StandIn {
        from: vec![Reference::new("read", ["total", "näive"])],
        shown_as: Some("[the total step 1 would give back]".to_owned()),
    };
    let would_do = WouldDo {
        action: planned.action.clone(),
        connection: planned.connection,
        inputs: planned.inputs.clone(),
        class: planned.class,
        leaves_computer: true,
        undo: planned.undo.clone(),
        stand_ins: BTreeMap::from([
            ("subject".to_owned(), stand_in.clone()),
            (
                "label".to_owned(),
                StandIn {
                    from: Vec::new(),
                    shown_as: None,
                },
            ),
        ]),
        sentence: "Would move \"a.pdf\" from “Inbox” into \u{0}Paid\n.".to_owned(),
        put_back: Some("Would move it back.".to_owned()),
        approved_by: Some(ask.clone()),
        would_ask: Some(StepId::from("ask")),
        why: NotDone::RestsOnStandIn,
        gives_back: nested.clone(),
    };
    // The same with everything that can be left out left out.
    let bare = WouldDo {
        connection: None,
        inputs: BTreeMap::new(),
        undo: None,
        stand_ins: BTreeMap::new(),
        put_back: None,
        approved_by: None,
        would_ask: None,
        why: NotDone::Changes,
        gives_back: Value::record([]),
        ..would_do.clone()
    };
    let would = |assuming: Vec<Assumption>, would: Would| {
        RunEvent::Would(WouldStep {
            step: step.clone(),
            occurrence: Occurrence::default(),
            assuming,
            would,
        })
    };
    let either_way = Assumption {
        step: StepId::from("large"),
        answer: Assumed::EitherWay,
    };
    let yes = Assumption {
        step: StepId::from("wet"),
        answer: Assumed::Yes,
    };
    let no = Assumption {
        step: StepId::from("dry"),
        answer: Assumed::No,
    };
    vec![
        tried,
        would(vec![either_way, yes], Would::Do(Box::new(would_do.clone()))),
        would(Vec::new(), Would::Do(Box::new(bare))),
        would(
            vec![no],
            Would::Ask(Box::new(WouldAsk {
                text: "Pay \"Acme\" 499.5?".to_owned(),
                answer: AskKind::Choice {
                    options: vec!["Yes".to_owned(), "Später".to_owned()],
                },
                who: vec![
                    Who::Me,
                    Who::Person {
                        name: "Sam".to_owned(),
                    },
                ],
                expires_after_ms: u64::MAX,
                then: WhenExpired::AskSomeoneElse,
                covers: Some(Covered {
                    stand_ins: would_do.stand_ins,
                    ..Covered::of(planned)
                }),
                gives_back: nested.clone(),
            })),
        ),
        would(
            Vec::new(),
            Would::Wait(WouldWait {
                ms: 600_000,
                cut_short: true,
            }),
        ),
        would(
            Vec::new(),
            Would::Stop {
                message: "All done: ½ ≠ ¼".to_owned(),
            },
        ),
        would(
            Vec::new(),
            Would::EitherWay {
                because: stand_in.from,
            },
        ),
        would(
            Vec::new(),
            Would::End {
                why: WouldEnd::Failed {
                    reason: "The step has no result to use.".to_owned(),
                },
            },
        ),
        RunEvent::Would(WouldStep {
            step: step.clone(),
            occurrence: Occurrence(vec![2, 0]),
            assuming: Vec::new(),
            would: Would::End {
                why: WouldEnd::Limit {
                    limit: LimitHit::Sends,
                },
            },
        }),
        RunEvent::WaitCutShort { wait: ask },
        RunEvent::Finished {
            outcome: Outcome::Trial {
                end: Box::new(Outcome::Done),
                would_stop_at: 0,
            },
        },
        RunEvent::Finished {
            outcome: Outcome::Trial {
                end: Box::new(Outcome::StoppedByStep {
                    step,
                    message: "It would say: “done”".to_owned(),
                }),
                would_stop_at: u32::MAX,
            },
        },
    ]
}

/// The name each kind of entry is saved under, as the core pins them in
/// `every_kind_of_entry_has_a_name_in_the_saved_journal`, with the two only a
/// trial run writes.
const KINDS: [&str; 20] = [
    "started",
    "resumed",
    "step_planned",
    "step_finished",
    "step_failed",
    "outcome_unknown",
    "refused_by_gate",
    "wait_opened",
    "wait_answered",
    "wait_expired",
    "timer_set",
    "timer_fired",
    "undo_started",
    "undo_finished",
    "undo_failed",
    "limit_reached",
    "stopped",
    "finished",
    "would",
    "wait_cut_short",
];

fn kind_of(event: &RunEvent) -> String {
    match serde_json::to_value(event).expect("an event is JSON") {
        serde_json::Value::String(only) => only,
        other => other
            .as_object()
            .and_then(|fields| fields.keys().next().cloned())
            .expect("an event is saved under its kind"),
    }
}

#[tokio::test]
async fn every_kind_of_entry_reads_back_as_it_was_written() {
    let folder = Folder::new("every-kind");
    let directory = folder.store();
    let store = open(&directory).await;
    let definition = asked_first("notify.show");
    let run = RunId::from("run-\u{e9}-1");
    let events = one_of_every_kind(&run, &definition);
    let kinds: BTreeSet<String> = events.iter().map(kind_of).collect();
    assert_eq!(kinds, KINDS.iter().map(|kind| (*kind).to_owned()).collect());

    // The store decides nothing, so it keeps every one of these, whether or
    // not the fold would act on it.
    let mut state = RunState::default();
    let mut written = Vec::new();
    for (owner, event) in (1_u64..).zip(events) {
        let at = Timestamp(i64::try_from(owner).unwrap() * 1_000 - 7);
        let entry = state.entry(owner, at, event);
        let _refused = state.apply(&entry);
        let index = RunIndex::of(&state);
        if written.is_empty() {
            let trigger = TriggerEventId::new("mail:msg-\u{1F4E7}-77");
            let claim = store
                .start_run(&definition.id, &trigger, &run, entry.clone(), index)
                .await
                .unwrap();
            assert_eq!(claim, StartClaim::Started);
        } else {
            store.append(&run, entry.clone(), index).await.unwrap();
        }
        written.push(entry);
    }
    assert!(state.damage().is_none());

    // Read back at once, and again from the disk after the store is closed.
    let mut store = Some(store);
    for _ in 0..2 {
        let store = match store.take() {
            Some(still_open) => still_open,
            None => open(&directory).await,
        };
        let stored = store.load(&run).await.unwrap();
        assert_eq!(stored.entries.len(), written.len());
        for (back, entry) in stored.entries.iter().zip(&written) {
            assert_eq!(back, entry, "entry {} came back changed", entry.seq);
            assert_eq!(back.hash(), entry.hash(), "entry {}", entry.seq);
            // The saved form is the same text, name for name.
            assert_eq!(
                serde_json::to_string(back).unwrap(),
                serde_json::to_string(entry).unwrap()
            );
        }
        assert_eq!(stored.head, state.journal_head());
        assert_eq!(stored.state().unwrap(), state);
        drop(store);
    }
}

#[tokio::test]
async fn a_run_reads_back_the_same_at_every_position_after_the_store_is_reopened() {
    let folder = Folder::new("whole-run");
    let directory = folder.store();
    let definition = question_then_timer();
    let run = RunId::from("run-1");
    let trigger = TriggerEventId::by_hand("press-1");

    // What the run should be at each position, kept here in memory.
    let mut entries: Vec<JournalEntry> = Vec::new();
    let mut kinds: Vec<String> = Vec::new();
    let mut now = 1_000_i64;
    let mut owner = 0;
    let mut asked = false;
    let mut timed = false;
    loop {
        // The store is closed and opened again before every single entry.
        let store = open(&directory).await;
        if entries.is_empty() {
            owner = store.next_owner().await.unwrap();
            entries.push(begin(&store, &definition, "run-1", &trigger, owner, now).await);
            kinds.push("started".to_owned());
        } else {
            // Exactly what was written is what comes back.
            let stored = store.load(&run).await.unwrap();
            assert_eq!(stored.entries, entries);
            let state = stored.state().unwrap();
            assert_eq!(state, fold(&entries));
            assert_eq!(stored_index(&store, &run).await, RunIndex::of(&state));

            let effects = next(&state, &definition, Timestamp(now)).unwrap();
            let event = match effects.as_slice() {
                [] => {
                    // Nothing to do until the world moves: a person answers,
                    // the action finishes, or the time comes.
                    if let Some(open) = state.open_waits().first() {
                        now += 5_000;
                        RunEvent::WaitAnswered {
                            wait: open.wait.clone(),
                            by: Who::Me,
                            from: ActedFrom::ThisComputer,
                            answer: Answer::Yes,
                            content: open.content,
                        }
                    } else if let Some(RunEvent::StepPlanned(planned)) =
                        entries.last().map(|entry| &entry.event)
                    {
                        now += 250;
                        RunEvent::finished(planned, Value::record([]))
                    } else {
                        let due = wake_at(&state, &definition).expect("the run waits for a time");
                        now = due.0;
                        continue;
                    }
                }
                [effect] => {
                    asked |= matches!(effect, Effect::OpenWait { .. });
                    timed |= matches!(effect, Effect::SetTimer { .. });
                    effect.event()
                }
                several => panic!("expected one thing to do, got {several:?}"),
            };
            let mut state = state;
            let entry = state.entry(owner, Timestamp(now), event);
            state.apply(&entry).unwrap();
            store
                .append(&run, entry.clone(), RunIndex::of(&state))
                .await
                .unwrap();
            kinds.push(kind_of(&entry.event));
            entries.push(entry);
        }
        let finished = !fold(&entries).is_in_progress();
        drop(store);
        if finished {
            break;
        }
    }
    assert!(asked && timed, "the run passed a question and a timer");
    assert_eq!(
        kinds,
        [
            "started",
            "wait_opened",
            "wait_answered",
            "step_planned",
            "step_finished",
            "timer_set",
            "timer_fired",
            "finished"
        ]
    );

    // Closed for the last time and opened again: a finished run, whole.
    let store = open(&directory).await;
    let stored = store.load(&run).await.unwrap();
    assert_eq!(stored.entries, entries);
    let state = stored.state().unwrap();
    assert_eq!(
        state.outcome(),
        Some(&Outcome::StoppedByStep {
            step: StepId::from("done"),
            message: "All done.".to_owned(),
        })
    );
    assert_eq!(state.rejected(), []);
    let index = stored_index(&store, &run).await;
    assert_eq!(index, RunIndex::of(&state));
    assert!(!index.in_progress && index.waits.is_empty() && index.timers.is_empty());
    assert_eq!(
        (index.started_at, index.ended_at),
        (Some(Timestamp(1_000)), entries.last().map(|last| last.at))
    );
    assert_eq!(
        index.summary,
        RunSummary::Ended {
            outcome: RunEnding::SaidStop,
            words: "It finished and said: \"All done.\".".to_owned(),
        }
    );
    assert_eq!(
        store
            .runs_started_since(&definition.id, Timestamp(1_000))
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        store
            .runs_started_since(&definition.id, Timestamp(1_001))
            .await
            .unwrap(),
        0
    );
    // A driver that starts now takes a higher number than the one that ran it.
    assert!(store.next_owner().await.unwrap() > owner);
}

/// A question that was settled may be asked again under the same name with
/// other content. The index then holds the new one, once.
#[tokio::test]
async fn a_question_asked_again_under_the_same_name_is_one_row() {
    let folder = Folder::new("asked-again");
    let store = open(&folder.store()).await;
    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::by_hand("press-1");
    let run = RunId::from("run-1");
    let first = begin(&store, &definition, "run-1", &trigger, 1, 1_000).await;
    let name = WaitId::trouble(&StepId::from("only"), 1);
    let question = |reason: &str| {
        WaitOpened::new(
            &run,
            definition.hash(),
            name.clone(),
            Asked::Failed {
                action: ActionName::from("notify.show"),
                reason: reason.to_owned(),
                choices: vec![Choice::TryAgain, Choice::LeaveIt],
            },
            vec![Who::Me],
            None,
            None,
        )
    };
    let other = WaitOpened::new(
        &run,
        definition.hash(),
        WaitId::question(&StepId::from("ask"), 1),
        Asked::Question {
            text: "Go ahead?".to_owned(),
            answer: AskKind::Approval,
        },
        vec![Who::Me],
        None,
        None,
    );

    // The adapter stores the index it is handed, so the test hands it one.
    let mut entries = vec![first];
    let mut append = async |waits: Vec<WaitOpened>| {
        let entry = fold(&entries).entry(1, Timestamp(2_000), RunEvent::Resumed);
        entries.push(entry.clone());
        let index = RunIndex {
            in_progress: true,
            waits,
            timers: Vec::new(),
            ..index_of(&entries)
        };
        store.append(&run, entry, index).await.unwrap();
    };
    let asked = |waits: Vec<OpenWait>| -> Vec<WaitOpened> {
        waits.into_iter().map(|open| open.wait).collect()
    };

    append(vec![question("It timed out."), other.clone()]).await;
    assert_eq!(
        asked(store.open_waits().await.unwrap()),
        [question("It timed out."), other.clone()]
    );
    // Asked again, with other words and so another hash, in another place.
    let again = question("It timed out a second time.");
    assert_ne!(again.content, question("It timed out.").content);
    append(vec![other.clone(), again.clone()]).await;
    assert_eq!(
        asked(store.open_waits().await.unwrap()),
        [other.clone(), again.clone()]
    );
    // Even two under one name in a single index are one row: the later.
    append(vec![question("First."), question("Second.")]).await;
    assert_eq!(
        asked(store.open_waits().await.unwrap()),
        [question("Second.")]
    );
    // And an index with none leaves none.
    append(Vec::new()).await;
    assert_eq!(store.open_waits().await.unwrap(), []);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn writers_racing_for_one_place_let_exactly_one_in() {
    const WRITERS: u64 = 16;
    const PLACES: u64 = 12;
    let folder = Folder::new("race-append");
    let store = open(&folder.store()).await;
    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::by_hand("press-1");
    let run = RunId::from("run-1");
    let mut entries = vec![begin(&store, &definition, "run-1", &trigger, 1, 1_000).await];

    for place in 1..=PLACES {
        let state = fold(&entries);
        let mut racing = tokio::task::JoinSet::new();
        for writer in 0..WRITERS {
            // Every writer has its own entry for the same place: the time
            // differs, so the hashes do.
            let at = i64::try_from(place * 1_000 + writer).unwrap();
            let entry = state.entry(1, Timestamp(at), RunEvent::Resumed);
            let index = index_of(&entries);
            let store = store.clone();
            let run = run.clone();
            racing.spawn(async move {
                let outcome = store.append(&run, entry.clone(), index).await;
                (entry, outcome)
            });
        }
        let mut won = Vec::new();
        while let Some(writer) = racing.join_next().await {
            let (entry, outcome) = writer.unwrap();
            match outcome {
                Ok(()) => won.push(entry),
                Err(error) => assert_eq!(
                    error,
                    WorkflowError::Conflict {
                        expected: place,
                        found: place + 1
                    },
                    "a writer that lost the place is told the journal moved on"
                ),
            }
        }
        assert_eq!(
            won.len(),
            1,
            "place {place} was taken by {} writers",
            won.len()
        );
        entries.extend(won);
        // The journal holds the winner's entry and nobody else's.
        let stored = store.load(&run).await.unwrap();
        assert_eq!(stored.entries, entries);
        assert_eq!(stored.head, fold(&entries).journal_head());
    }
    let stored = store.load(&run).await.unwrap();
    assert_eq!(stored.state().unwrap().position(), PLACES + 1);
}

/// Writers of different runs do not get in each other's way: every one of
/// them is let in, and no run's index is touched by another's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn runs_written_side_by_side_do_not_disturb_each_other() {
    const RUNS: u64 = 12;
    let folder = Folder::new("side-by-side");
    let store = open(&folder.store()).await;
    let definition = question_then_timer();
    let mut writers = tokio::task::JoinSet::new();
    for number in 0..RUNS {
        let store = store.clone();
        let definition = definition.clone();
        writers.spawn(async move {
            let name = format!("run-{number}");
            let trigger = TriggerEventId::by_hand(&format!("press-{number}"));
            begin(&store, &definition, &name, &trigger, 1, 1_000).await;
            let driver = Driver {
                store: &store,
                definition,
                run: RunId::new(name),
                owner: 1,
                now: 1_000,
            };
            // Up to the question for the even runs, and on to the running
            // step for the odd ones, so the index differs from run to run.
            let wait = driver.open_wait().await;
            if number % 2 == 1 {
                driver.answer(&wait, Answer::Yes).await;
                driver.run_step().await;
            }
            driver.run.clone()
        });
    }
    let mut runs = Vec::new();
    while let Some(writer) = writers.join_next().await {
        runs.push(writer.expect("no writer was turned away"));
    }
    runs.sort();
    assert_eq!(
        store.runs_in_progress().await.unwrap(),
        runs.iter()
            .map(|run| (run.clone(), definition.id.clone()))
            .collect::<Vec<_>>()
    );
    let mut asking = 0;
    for run in &runs {
        let state = state_of(&store, run).await;
        assert_eq!(state.rejected(), []);
        let index = stored_index(&store, run).await;
        assert_eq!(index, RunIndex::of(&state), "{run}");
        asking += index.waits.len();
    }
    assert_eq!(asking, usize::try_from(RUNS / 2).unwrap());
    assert_eq!(store.open_waits().await.unwrap().len(), asking);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_event_delivered_by_many_at_once_starts_one_run() {
    const DELIVERIES: usize = 16;
    let folder = Folder::new("race-start");
    let store = open(&folder.store()).await;
    let definition = asked_first("message.send");
    for round in 0..6 {
        let trigger = TriggerEventId::new(format!("mail:msg-{round}"));
        let mut racing = tokio::task::JoinSet::new();
        for delivery in 0..DELIVERIES {
            let name = format!("run-{round}-{delivery}");
            let first = first_entry(&definition, &name, &trigger, 1, 1_000);
            let index = index_of(std::slice::from_ref(&first));
            let store = store.clone();
            let workflow = definition.id.clone();
            let trigger = trigger.clone();
            racing.spawn(async move {
                let run = RunId::new(name);
                let claim = store
                    .start_run(&workflow, &trigger, &run, first, index)
                    .await
                    .expect("a delivery is answered, never failed");
                (run, claim)
            });
        }
        let mut started = Vec::new();
        let mut refused = Vec::new();
        while let Some(delivery) = racing.join_next().await {
            let (run, claim) = delivery.unwrap();
            match claim {
                StartClaim::Started => started.push(run),
                StartClaim::AlreadyUsed { run: earlier } => refused.push((run, earlier)),
            }
        }
        assert_eq!(started.len(), 1, "round {round}: {started:?} all started");
        assert_eq!(refused.len(), DELIVERIES - 1);
        for (run, earlier) in refused {
            // Every refused delivery is told which run the event did start.
            assert_eq!(earlier, started[0]);
            assert_eq!(
                store.load(&run).await,
                Err(WorkflowError::NotFound(run.to_string()))
            );
        }
        assert_eq!(
            store
                .load(&started[0])
                .await
                .unwrap()
                .state()
                .unwrap()
                .position(),
            1
        );
        assert_eq!(
            store
                .runs_started_since(&definition.id, Timestamp(0))
                .await
                .unwrap(),
            round + 1
        );
    }
    assert_eq!(store.runs_in_progress().await.unwrap().len(), 6);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_owner_number_is_never_handed_out_twice() {
    const CALLERS: usize = 8;
    const EACH: usize = 25;
    let folder = Folder::new("owners");
    let directory = folder.store();
    let store = open(&directory).await;
    // Two handles on the one opened store, as the memory port and the
    // workflow port will be.
    let handles = [store.clone(), store.clone()];
    let mut callers = tokio::task::JoinSet::new();
    for caller in 0..CALLERS {
        let store = handles[caller % 2].clone();
        callers.spawn(async move {
            let mut taken = Vec::new();
            for _ in 0..EACH {
                taken.push(store.next_owner().await.expect("an owner number"));
            }
            taken
        });
    }
    let mut all = Vec::new();
    while let Some(caller) = callers.join_next().await {
        let taken = caller.unwrap();
        // Each caller sees its own numbers only go up.
        assert!(taken.windows(2).all(|pair| pair[0] < pair[1]));
        all.extend(taken);
    }
    let distinct: BTreeSet<u64> = all.iter().copied().collect();
    assert_eq!(
        distinct.len(),
        CALLERS * EACH,
        "a number was handed out twice"
    );
    let highest = *distinct.last().unwrap();
    assert_eq!(highest, u64::try_from(CALLERS * EACH).unwrap());

    // The folder has one owner at a time: a second opening is turned away
    // while the first is open, so two openings can never count side by side.
    let second = SurrealStore::open(StoreConfig::on_disk(&directory)).await;
    let Err(MemoryError::Unavailable(why)) = second else {
        panic!("a second opening of an open folder was let in");
    };
    assert!(why.contains("already locked"), "{why}");

    // Closed and opened again, as after a restart, the count carries on.
    drop(handles);
    drop(store);
    let reopened = open(&directory).await;
    assert_eq!(reopened.next_owner().await.unwrap(), highest + 1);
    drop(reopened);
    let again = open(&directory).await;
    assert_eq!(again.next_owner().await.unwrap(), highest + 2);
}

#[tokio::test]
async fn a_first_entry_is_held_to_the_same_rule_as_every_other() {
    let folder = Folder::new("first-entry");
    let store = open(&folder.store()).await;
    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::by_hand("press-1");
    let run = RunId::from("run-1");
    let good = first_entry(&definition, "run-1", &trigger, 1, 1_000);
    let index = index_of(std::slice::from_ref(&good));

    // It names another run.
    let foreign = first_entry(&definition, "run-2", &trigger, 1, 1_000);
    assert_eq!(
        store
            .start_run(&definition.id, &trigger, &run, foreign, index.clone())
            .await,
        Err(WorkflowError::WrongRun)
    );
    // It is not entry 0.
    let mut late = good.clone();
    late.seq = 4;
    assert_eq!(
        store
            .start_run(&definition.id, &trigger, &run, late, index.clone())
            .await,
        Err(WorkflowError::Conflict {
            expected: 4,
            found: 0
        })
    );
    // It claims to follow something.
    let mut chained = good.clone();
    chained.prev = Some(ContentHash::of(b"nothing"));
    assert_eq!(
        store
            .start_run(&definition.id, &trigger, &run, chained, index.clone())
            .await,
        Err(WorkflowError::Conflict {
            expected: 0,
            found: 0
        })
    );
    // None of them used the event up or left a row behind.
    assert_eq!(
        store.load(&run).await,
        Err(WorkflowError::NotFound("run-1".to_owned()))
    );
    assert_eq!(store.runs_in_progress().await.unwrap(), []);
    assert_eq!(
        store
            .start_run(&definition.id, &trigger, &run, good.clone(), index.clone())
            .await,
        Ok(StartClaim::Started)
    );

    // A run's name is never used twice: another event cannot write over the
    // journal that is there.
    let before = store.load(&run).await.unwrap();
    let other = TriggerEventId::by_hand("press-2");
    let again = first_entry(&definition, "run-1", &other, 1, 5_000);
    assert_eq!(
        store
            .start_run(&definition.id, &other, &run, again, index.clone())
            .await,
        Err(WorkflowError::Conflict {
            expected: 0,
            found: 1
        })
    );
    assert_eq!(store.load(&run).await.unwrap(), before);
    // And that event is still free to start a run of its own.
    let fresh = first_entry(&definition, "run-3", &other, 1, 5_000);
    let index = index_of(std::slice::from_ref(&fresh));
    assert_eq!(
        store
            .start_run(&definition.id, &other, &RunId::from("run-3"), fresh, index)
            .await,
        Ok(StartClaim::Started)
    );
    // The same event may start one run of each workflow.
    let mut second = asked_first("notify.show");
    second.id = WorkflowId::from("another");
    let first = first_entry(&second, "run-4", &trigger, 1, 6_000);
    let index = index_of(std::slice::from_ref(&first));
    assert_eq!(
        store
            .start_run(&second.id, &trigger, &RunId::from("run-4"), first, index)
            .await,
        Ok(StartClaim::Started)
    );
    assert_eq!(
        store.runs_in_progress().await.unwrap(),
        [
            (RunId::from("run-1"), definition.id.clone()),
            (RunId::from("run-3"), definition.id.clone()),
            (RunId::from("run-4"), second.id.clone()),
        ]
    );
    assert_eq!(
        store
            .runs_started_since(&second.id, Timestamp(i64::MIN))
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        store
            .runs_started_since(&definition.id, Timestamp(5_000))
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn an_entry_too_large_to_keep_is_refused_and_writes_nothing() {
    let folder = Folder::new("too-large");
    let store = open(&folder.store()).await;
    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::by_hand("press-1");
    let run = RunId::from("run-1");
    let first = begin(&store, &definition, "run-1", &trigger, 1, 1_000).await;
    let state = fold(std::slice::from_ref(&first));
    let step = StepId::from("only");

    // The largest result the core accepts, made of letters that each take six
    // bytes once written down. It is kept, and comes back the same.
    let largest = Value::text("\u{1}".repeat(MAX_RESULT_BYTES - 8));
    largest.check_size().unwrap();
    let kept = state.entry(
        1,
        Timestamp(2_000),
        RunEvent::StepFinished {
            step: step.clone(),
            occurrence: Occurrence::default(),
            attempt: 1,
            result: largest,
        },
    );
    let bytes = serde_json::to_string(&kept).unwrap().len();
    assert!(bytes > 6 * (MAX_RESULT_BYTES - 8) && bytes < MAX_ENTRY_BYTES);
    let entries = vec![first, kept.clone()];
    store
        .append(&run, kept.clone(), index_of(&entries))
        .await
        .unwrap();
    let stored = store.load(&run).await.unwrap();
    assert_eq!(stored.entries[1].hash(), kept.hash());
    assert_eq!(stored.entries, entries);

    // One byte over the bound is refused in plain words, with sizes and no
    // content, and nothing is written.
    let padding = MAX_ENTRY_BYTES + 1
        - serde_json::to_string(&fold(&entries).entry(
            1,
            Timestamp(3_000),
            RunEvent::StepFailed {
                step: step.clone(),
                occurrence: Occurrence::default(),
                attempt: 1,
                reason: String::new(),
            },
        ))
        .unwrap()
        .len();
    let too_large = fold(&entries).entry(
        1,
        Timestamp(3_000),
        RunEvent::StepFailed {
            step,
            occurrence: Occurrence::default(),
            attempt: 1,
            reason: "s".repeat(padding),
        },
    );
    assert_eq!(
        serde_json::to_string(&too_large).unwrap().len(),
        MAX_ENTRY_BYTES + 1
    );
    let refused = store
        .append(&run, too_large.clone(), index_of(&entries))
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        WorkflowError::Backend(format!(
            "entry 2 of this run is {} bytes, and the most kept is {MAX_ENTRY_BYTES}",
            MAX_ENTRY_BYTES + 1
        ))
    );
    assert_eq!(store.load(&run).await.unwrap(), stored);
    // The same refusal for a first entry: the event is not used up.
    let other = TriggerEventId::by_hand("press-2");
    let mut huge_first = first_entry(&definition, "run-2", &other, 1, 1_000);
    if let RunEvent::Started { input, .. } = &mut huge_first.event {
        input.insert("blob".to_owned(), Value::text("s".repeat(MAX_ENTRY_BYTES)));
    }
    let index = index_of(std::slice::from_ref(&huge_first));
    assert!(matches!(
        store
            .start_run(
                &definition.id,
                &other,
                &RunId::from("run-2"),
                huge_first,
                index
            )
            .await,
        Err(WorkflowError::Backend(_))
    ));
    begin(&store, &definition, "run-2", &other, 1, 1_000).await;

    // A name too long to be the key of a row is refused the same way.
    let long = "n".repeat(MAX_NAME_BYTES + 1);
    let error = store.load(&RunId::new(long.clone())).await.unwrap_err();
    assert_eq!(
        error,
        WorkflowError::Backend(format!(
            "the name of this run is {} bytes long, and the most kept is {MAX_NAME_BYTES}",
            MAX_NAME_BYTES + 1
        ))
    );
    // A name of exactly that length, an empty one, and one made of what a
    // database might trip over are names like any.
    for name in [
        "n".repeat(MAX_NAME_BYTES),
        String::new(),
        "odd \0 ' \" ` ; -- [1, 2] workflow_run:⟨x⟩ \n name".to_owned(),
    ] {
        let event = TriggerEventId::new(format!("event-{}", name.len()));
        let first = first_entry(&definition, &name, &event, 1, 1_000);
        let index = index_of(std::slice::from_ref(&first));
        let run = RunId::new(name);
        assert_eq!(
            store
                .start_run(&definition.id, &event, &run, first.clone(), index)
                .await,
            Ok(StartClaim::Started)
        );
        assert_eq!(store.load(&run).await.unwrap().entries, [first]);
    }
}

/// A write that fails part of the way through leaves nothing behind: not the
/// entry, not the moved head, not the new index.
#[tokio::test]
async fn a_write_that_fails_half_way_leaves_no_part_of_itself() {
    let folder = Folder::new("half-way");
    let store = open(&folder.store()).await;
    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::by_hand("press-1");
    let run = RunId::from("run-1");
    begin(&store, &definition, "run-1", &trigger, 1, 1_000).await;
    let driver = Driver {
        store: &store,
        definition,
        run: run.clone(),
        owner: 1,
        now: 1_000,
    };
    let wait = driver.open_wait().await;
    let before = store.load(&run).await.unwrap();

    // The row where the write's last statement will put a timer is filed
    // under another run behind the adapter's back. The statement that clears
    // this run's timers then leaves it, and the write fails after its entry,
    // its head and its questions have all been written inside the transaction.
    let misfile = "UPDATE type::record('workflow_timer', ['run-1', 0]) SET run = 'someone-else';";
    store.db.query(misfile).await.unwrap().check().unwrap();
    let index_before = stored_index(&store, &run).await;
    assert_eq!(index_before.waits, std::slice::from_ref(&wait));
    assert_eq!(index_before.timers.len(), 1);
    let mut state = before.state().unwrap();
    let answered = state.entry(
        1,
        Timestamp(2_000),
        RunEvent::WaitAnswered {
            wait: wait.wait.clone(),
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            answer: Answer::Yes,
            content: wait.content,
        },
    );
    state.apply(&answered).unwrap();
    let index = RunIndex::of(&state);
    assert!(index.waits.is_empty() && !index.timers.is_empty());
    let failed = store
        .append(&run, answered.clone(), index.clone())
        .await
        .unwrap_err();
    assert!(
        matches!(&failed, WorkflowError::Backend(why) if why.starts_with("writing an entry: ")),
        "{failed:?}"
    );
    // Nothing of it is there: the journal ends where it did, and the question
    // the failed write would have closed is still open.
    assert_eq!(store.load(&run).await.unwrap(), before);
    assert_eq!(stored_index(&store, &run).await, index_before);

    // With the obstacle gone the very same write goes through whole.
    store
        .db
        .query("DELETE type::record('workflow_timer', ['run-1', 0]);")
        .await
        .unwrap()
        .check()
        .unwrap();
    store.append(&run, answered, index.clone()).await.unwrap();
    assert_eq!(state_of(&store, &run).await, state);
    assert_eq!(stored_index(&store, &run).await, index);
}

/// The workflow tables are defined when they are missing or their definition
/// changed, and left alone otherwise: defining an index again rebuilds it.
#[tokio::test]
async fn the_workflow_tables_are_defined_once_and_again_only_when_they_change() {
    /// A comment put on an index by hand survives only while nobody redefines it.
    const MARK: &str = "DEFINE INDEX OVERWRITE workflow_entry_place ON workflow_entry \
                        FIELDS run, position UNIQUE COMMENT 'kept';";
    async fn marked(store: &SurrealStore) -> bool {
        use surrealdb::types::ToSql as _;
        let indexes: Option<surrealdb::types::Object> = store
            .db
            .query("INFO FOR TABLE workflow_entry;")
            .await
            .unwrap()
            .take("indexes")
            .unwrap();
        indexes
            .unwrap()
            .get("workflow_entry_place")
            .unwrap()
            .to_sql()
            .contains("kept")
    }
    let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
    store.db.query(MARK).await.unwrap().check().unwrap();
    store.apply_workflow_schema().await.unwrap();
    assert!(marked(&store).await, "an unchanged index was redefined");

    // A different saved fingerprint is what a changed definition looks like.
    store
        .db
        .query("UPDATE meta:workflow_schema SET definitions = 'an earlier build';")
        .await
        .unwrap()
        .check()
        .unwrap();
    store.apply_workflow_schema().await.unwrap();
    assert!(!marked(&store).await, "a changed definition was kept");
    store.db.query(MARK).await.unwrap().check().unwrap();
    store.apply_workflow_schema().await.unwrap();
    assert!(marked(&store).await);
}

/// A folder written by a Sovra that knew nothing of workflows, opened the way
/// that Sovra opened it: the address without the sync setting, and only the
/// tables every store carried.
#[tokio::test]
async fn a_folder_written_before_workflows_existed_gains_the_tables_and_loses_nothing() {
    /// A comment put on an index by hand survives only while nobody redefines
    /// the index, so it shows whether opening rebuilt memory's indexes.
    const MARK: &str =
        "DEFINE INDEX OVERWRITE fact_created ON fact FIELDS created_at COMMENT 'kept';";
    async fn marked(store: &SurrealStore) -> bool {
        use surrealdb::types::ToSql as _;
        let indexes: Option<surrealdb::types::Object> = store
            .db
            .query("INFO FOR TABLE fact;")
            .await
            .unwrap()
            .take("indexes")
            .unwrap();
        indexes
            .unwrap()
            .get("fact_created")
            .unwrap()
            .to_sql()
            .contains("kept")
    }

    let folder = Folder::new("before-workflows");
    let directory = folder.store();
    let config = StoreConfig::on_disk(&directory);
    let earlier = {
        let db = surrealdb::engine::any::connect(format!("surrealkv://{}", directory.display()))
            .await
            .unwrap();
        db.use_ns(&config.namespace)
            .use_db(&config.database)
            .await
            .unwrap();
        SurrealStore {
            db,
            config: config.clone(),
            last_fact_ms: Arc::new(AtomicI64::new(0)),
            shown: crate::shown_chats::ShownChats::default(),
            encrypted: None,
        }
    };
    // `apply_schema` is the whole of what `open` applied before this change.
    earlier.apply_schema().await.unwrap();
    let fact = earlier
        .save_fact(NewFact {
            content: "Written before workflows existed".into(),
            entities: vec!["Maya".into()],
            source: None,
            embedding: None,
            valid_at: None,
            replaces: None,
        })
        .await
        .unwrap();
    earlier.db.query(MARK).await.unwrap().check().unwrap();
    let before = table_names(&earlier).await;
    assert!(before.contains("fact"));
    assert!(
        before.iter().all(|table| !table.starts_with("workflow")),
        "the earlier folder already had workflow tables: {before:?}"
    );
    drop(earlier);

    let store = open(&directory).await;
    let after = table_names(&store).await;
    assert!(
        after.is_superset(&before),
        "a table was lost: {before:?} {after:?}"
    );
    for table in [
        "workflow_run",
        "workflow_entry",
        "workflow_trigger",
        "workflow_wait",
        "workflow_timer",
        "workflow_counter",
    ] {
        assert!(after.contains(table), "{table} is missing");
    }
    // What was there is still there, and memory's indexes were left alone.
    assert_eq!(
        store.memory_fact(&fact).await.unwrap().content,
        "Written before workflows existed"
    );
    assert!(marked(&store).await, "opening rebuilt memory's indexes");
    // And workflows work in it.
    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::by_hand("press-1");
    let run = RunId::from("run-1");
    let owner = store.next_owner().await.unwrap();
    assert_eq!(owner, 1);
    begin(&store, &definition, "run-1", &trigger, owner, 1_000).await;
    assert_eq!(state_of(&store, &run).await.position(), 1);
    drop(store);

    // Opened once more, nothing is defined again and everything is still there.
    let store = open(&directory).await;
    assert!(marked(&store).await);
    assert_eq!(table_names(&store).await, after);
    assert_eq!(state_of(&store, &run).await.position(), 1);
    assert_eq!(
        store.memory_fact(&fact).await.unwrap().content,
        "Written before workflows existed"
    );
}

#[test]
fn the_address_the_app_opens_says_every_commit_is_synced() {
    // `StoreConfig::on_disk` is what the composition root calls.
    assert_eq!(
        StoreConfig::on_disk("/home/someone/.local/share/sovra/memory").address(),
        "surrealkv:///home/someone/.local/share/sovra/memory?sync=every"
    );
    assert_eq!(
        StoreConfig::on_disk("relative/folder").address(),
        "surrealkv://relative/folder?sync=every"
    );
    // The engine reads everything after the first `?` as settings.
    assert_eq!(
        StoreConfig::on_disk("/data/odd?name").address(),
        "surrealkv:///data/odd?name&sync=every"
    );
    // Nothing is synced in memory, and a server has its own settings.
    assert_eq!(StoreConfig::in_memory().address(), "mem://");
    let remote = StoreConfig::new(super::StoreLocation::Remote {
        url: "ws://127.0.0.1:8000".to_owned(),
    });
    assert_eq!(remote.address(), "ws://127.0.0.1:8000");
}

/// Everything said through `tracing` on this thread while it is installed.
#[derive(Clone, Default)]
struct Listener(Arc<Mutex<Vec<String>>>);

impl Listener {
    fn lines(&self) -> Vec<String> {
        self.0.lock().expect("the listener is not poisoned").clone()
    }

    fn note(&self, target: &str, fields: &str) {
        self.0
            .lock()
            .expect("the listener is not poisoned")
            .push(format!("{target}: {fields}"));
    }
}

struct Said(String);

impl tracing::field::Visit for Said {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write as _;
        let _ = write!(self.0, "{}={value:?} ", field.name());
    }
}

impl tracing::Subscriber for Listener {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut said = Said(String::new());
        span.record(&mut said);
        self.note(span.metadata().target(), &said.0);
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, span: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut said = Said(String::new());
        values.record(&mut said);
        self.note(&format!("span {}", span.into_u64()), &said.0);
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut said = Said(String::new());
        event.record(&mut said);
        self.note(event.metadata().target(), &said.0);
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

/// The spelling in the address is only right if the engine reads it. A word it
/// does not know is dropped without an error, so this listens to what the
/// engine says it opened with.
#[tokio::test]
async fn the_engine_hears_the_sync_setting_in_the_address() {
    let folder = Folder::new("sync-heard");
    let listener = Listener::default();
    let listening = tracing::subscriber::set_default(listener.clone());

    let directory = folder.store();
    let store = SurrealStore::open(StoreConfig::on_disk(&directory))
        .await
        .unwrap();
    let heard = listener.lines();
    assert!(
        heard
            .iter()
            .any(|line| line.contains("Sync mode: every transaction commit")),
        "the engine did not say it syncs every commit: {heard:#?}"
    );
    assert!(heard.iter().all(|line| !line.contains("Sync mode: never")));
    // The setting was taken as a setting, not as part of the folder's name.
    assert!(directory.is_dir());
    let siblings: Vec<_> = std::fs::read_dir(&folder.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(siblings, ["store"]);
    drop(store);

    // The control: the same listening does hear another setting, so the check
    // above would fail if the engine stopped reading the address.
    let other = folder.0.join("unsynced");
    let unsynced =
        surrealdb::engine::any::connect(format!("surrealkv://{}?sync=never", other.display()))
            .await
            .unwrap();
    let heard = listener.lines();
    assert!(
        heard.iter().any(|line| line.contains("Sync mode: never")),
        "the control was not heard: {heard:#?}"
    );
    drop(unsynced);
    drop(listening);
}

/// Entries can hold private things. The adapter logs names, numbers and sizes,
/// never content.
#[tokio::test]
async fn what_an_entry_holds_is_never_written_to_the_log() {
    const SECRET: &str = "the-secret-of-this-test";
    let folder = Folder::new("private-log");
    let store = open(&folder.store()).await;
    let listener = Listener::default();
    let listening = tracing::subscriber::set_default(listener.clone());

    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::by_hand("press-1");
    let run = RunId::from("run-1");
    let mut first = first_entry(&definition, "run-1", &trigger, 1, 1_000);
    if let RunEvent::Started { input, .. } = &mut first.event {
        input.insert("note".to_owned(), Value::text(SECRET));
    }
    let index = index_of(std::slice::from_ref(&first));
    store
        .start_run(&definition.id, &trigger, &run, first.clone(), index)
        .await
        .unwrap();
    // A question whose words are private, in the journal and in the index.
    let question = WaitOpened::new(
        &run,
        definition.hash(),
        WaitId::question(&StepId::from("ask"), 1),
        Asked::Question {
            text: format!("Send {SECRET}?"),
            answer: AskKind::Approval,
        },
        vec![Who::Me],
        None,
        None,
    );
    let state = fold(std::slice::from_ref(&first));
    let asked = state.entry(1, Timestamp(2_000), RunEvent::WaitOpened(question.clone()));
    // What the list says of a run can hold a person's words too.
    let index = RunIndex {
        in_progress: true,
        waits: vec![question],
        timers: vec![(TimerRef::RunTime, Timestamp(9_000))],
        summary: RunSummary::Ended {
            outcome: RunEnding::SaidStop,
            words: format!("It finished and said: {SECRET}"),
        },
        ..RunIndex::of(&state)
    };
    store
        .append(&run, asked.clone(), index.clone())
        .await
        .unwrap();
    // Refusals and reads are logged no more loosely than writes.
    assert_eq!(
        store.append(&run, asked, index).await,
        Err(WorkflowError::Conflict {
            expected: 1,
            found: 2
        })
    );
    assert_eq!(store.load(&run).await.unwrap().entries.len(), 2);
    assert_eq!(store.open_waits().await.unwrap().len(), 1);
    assert_eq!(store.due_timers(Timestamp(9_000)).await.unwrap().len(), 1);
    // The list of runs carries the summary, and its words stay out of the log
    // when it is written, read and counted.
    let listed = store.list_runs(&definition.id, 10, None).await.unwrap();
    assert!(matches!(
        &listed[0].summary,
        RunSummary::Ended { words, .. } if words.contains(SECRET)
    ));
    assert_eq!(store.count_runs(&definition.id).await.unwrap(), 1);
    drop(listening);

    let heard = listener.lines();
    let ours: Vec<&String> = heard
        .iter()
        .filter(|line| line.starts_with("sovra_store_surreal"))
        .collect();
    // The adapter did log, so an empty log is not what passes this test.
    assert!(
        ours.iter()
            .any(|line| line.contains("workflow run started")),
        "{ours:#?}"
    );
    assert!(
        ours.iter()
            .any(|line| line.contains("workflow entry appended")),
        "{ours:#?}"
    );
    let leaked: Vec<&String> = heard.iter().filter(|line| line.contains(SECRET)).collect();
    assert!(leaked.is_empty(), "content reached the log: {leaked:#?}");
}

/// The four index questions are answered from the index tables alone. With
/// every journal entry taken away behind the adapter's back they still give
/// the same answers, and the plan of each uses the index made for it.
#[tokio::test]
async fn what_is_waiting_is_found_without_reading_a_journal() {
    use super::workflows::{DUE_TIMERS, OPEN_WAITS, RUNS_IN_PROGRESS, RUNS_STARTED_SINCE};

    let folder = Folder::new("index-only");
    let store = open(&folder.store()).await;
    let definition = question_then_timer();
    for number in 0..4 {
        let name = format!("run-{number}");
        let trigger = TriggerEventId::by_hand(&format!("press-{number}"));
        begin(&store, &definition, &name, &trigger, 1, 1_000 + number).await;
        let driver = Driver {
            store: &store,
            definition: definition.clone(),
            run: RunId::new(name),
            owner: 1,
            now: 1_000 + number,
        };
        driver.open_wait().await;
    }
    let answers = async || {
        (
            store.runs_in_progress().await.unwrap(),
            store
                .runs_started_since(&definition.id, Timestamp(1_002))
                .await
                .unwrap(),
            store.open_waits().await.unwrap(),
            store.due_timers(Timestamp(i64::MAX)).await.unwrap(),
        )
    };
    let before = answers().await;
    assert_eq!(
        (before.0.len(), before.1, before.2.len(), before.3.len()),
        (4, 2, 4, 8)
    );
    store
        .db
        .query("DELETE workflow_entry;")
        .await
        .unwrap()
        .check()
        .unwrap();
    assert_eq!(store.load(&RunId::from("run-0")).await.unwrap().entries, []);
    assert_eq!(answers().await, before);

    // How the engine means to answer each: which table, through which index.
    let plan = async |statement: &str| {
        let explained = format!("{} EXPLAIN;", statement.trim_end_matches(';'));
        let response = store
            .db
            .query(explained)
            .bind(("workflow", "ask-do-wait"))
            .bind(("since", 0))
            .bind(("now", 0))
            .await
            .unwrap()
            .check()
            .unwrap();
        format!("{response:?}")
    };
    for (statement, index) in [
        (RUNS_IN_PROGRESS, "workflow_run_in_progress"),
        (RUNS_STARTED_SINCE, "workflow_run"),
        (OPEN_WAITS, "workflow_wait"),
        (DUE_TIMERS, "workflow_timer_due"),
    ] {
        let plan = plan(statement).await;
        assert!(plan.contains(index), "{statement}: {plan}");
        assert!(!plan.contains("workflow_entry"), "{statement}: {plan}");
        assert!(!statement.contains("workflow_entry"));
    }
    // A journal is read through the index on its run, in order of position.
    let whole =
        plan("SELECT position, json FROM workflow_entry WHERE run = 'run-0' ORDER BY position;")
            .await;
    assert!(whole.contains("workflow_entry_place"), "{whole}");
    // So is the end of one, and the place it begins at is looked up too: the
    // entries before it are not read to be left out.
    let end = plan(
        "SELECT position, json FROM workflow_entry WHERE run = 'run-0' AND position >= 2 ORDER BY position;",
    )
    .await;
    assert!(end.contains("workflow_entry_place"), "{end}");
    assert!(end.contains("MoreThanEqual 2"), "{end}");
}
