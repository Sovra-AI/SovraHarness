//! Measures one version of the embedded engine, so that two versions can be compared.
//!
//! Built once against `SurrealDB` 3.3.5 and once against 4.1.6 for the trial of the
//! upgrade. It never touches Sovra's own data: every command takes the folder it
//! works in. `engine_settings` and `open_raw` are the only parts that differ
//! between the two builds.
#![allow(
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    missing_docs,
    reason = "a measuring tool for a trial, run by hand; what it prints is its result"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use sovra_core::artifacts::{Artifact, ArtifactDraft, ArtifactKind, ArtifactSource};
use sovra_core::file_index::semantic::EmbeddingVector;
use sovra_core::workflows::{
    ActedFrom, ActionCatalogue, ActionName, ActionSpec, Answer, AskKind, AskStep, Definition,
    DoStep, EditorOnly, Effect, EffectClass, Input, InputSpec, Limits, OnExpiry, Phrase, RunEvent,
    RunId, RunIndex, RunState, SCHEMA_VERSION, Shape, StartedBy, Step, StepId, StopStep, Template,
    TriggerEventId, Value as FlowValue, When, Who, WorkflowId, WorkflowStore, next, start,
};
use sovra_core::{
    ChatThread, Embedding, EpisodeKind, FactId, MemorySearch, MemorySearchHelper, MemoryStore,
    MemoryVector, NewEpisode, NewFact, RecallQuery, Timestamp,
};
use sovra_store_surreal::{StoreConfig, SurrealStore};
use surrealdb::Surreal;
use surrealdb::types::{Number, Object, ToSql as _, Value};

const VECTOR: usize = 384;

type Db = Surreal<surrealdb::engine::any::Any>;

/// Opens the engine itself, with a memtable and a block cache of a chosen size
/// (0 = what the engine would choose).
async fn open_raw(dir: &str, memtable: u64, cache: u64) -> Result<Db, String> {
    let mut settings =
        surrealdb::opt::Config::new().datastore_option("experimental_upgrade_from_3x", true);
    if memtable > 0 {
        settings = settings.datastore_option("surrealkv_max_memtable_size", memtable);
    }
    if cache > 0 {
        settings = settings.datastore_option("surrealkv_block_cache_capacity", cache);
    }
    // More of the engine's settings, as `name=value,name=value`.
    for pair in std::env::var("TRIAL_ENGINE").unwrap_or_default().split(',') {
        if let Some((name, value)) = pair.split_once('=') {
            settings = settings.datastore_option(name, value);
        }
    }
    let db = surrealdb::engine::any::connect((format!("surrealkv://{dir}?sync=every"), settings))
        .await
        .map_err(|e| e.to_string())?;
    db.use_ns("sovra")
        .use_db("memory")
        .await
        .map_err(|e| e.to_string())?;
    Ok(db)
}

// ---------------------------------------------------------------- measuring

fn status(field: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .and_then(|rest| rest.trim_start_matches(':').split_whitespace().next())
        .and_then(|number| number.parse().ok())
        .unwrap_or(0)
}

fn mib(kib: u64) -> f64 {
    kib as f64 / 1024.0
}

/// Processor time of this process so far, in seconds (100 ticks a second on Linux).
fn cpu() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let after = stat.rsplit_once(") ").unwrap().1;
    let fields: Vec<&str> = after.split(' ').collect();
    (fields[11].parse::<f64>().unwrap() + fields[12].parse::<f64>().unwrap()) / 100.0
}

fn folder_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| {
            let meta = entry.metadata().unwrap();
            if meta.is_dir() {
                folder_size(&entry.path())
            } else {
                use std::os::unix::fs::MetadataExt as _;
                meta.blocks() * 512
            }
        })
        .sum()
}

/// A repeatable sequence of numbers, the same in both builds.
struct Dice(u64);
impl Dice {
    fn roll(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

const WORDS: &[&str] = &[
    "garden", "invoice", "holiday", "recipe", "meeting", "letter", "doctor", "school", "travel",
    "budget", "music", "window", "coffee", "train", "winter", "project", "family", "kitchen",
    "Straße", "café", "ship", "river", "market", "paper", "lisbon", "tea", "bicycle", "orange",
];

fn prose(dice: &mut Dice, bytes: usize) -> String {
    let mut text = String::with_capacity(bytes + 16);
    while text.len() < bytes {
        text.push_str(WORDS[(dice.roll() % WORDS.len() as u64) as usize]);
        text.push(' ');
        if dice.roll() % 9 == 0 {
            text.push_str(&format!("{:x} ", dice.roll()));
        }
    }
    text
}

fn unit_vector(dice: &mut Dice) -> Vec<f32> {
    let raw: Vec<f32> = (0..VECTOR)
        .map(|_| (dice.roll() % 2_000) as f32 / 1_000.0 - 1.0)
        .collect();
    let length = raw.iter().map(|x| x * x).sum::<f32>().sqrt();
    raw.into_iter().map(|x| x / length).collect()
}

fn thread(id: &str, at: i64, messages: usize, bytes: usize, dice: &mut Dice) -> ChatThread {
    let mut chat = ChatThread::new(id, Timestamp(1_000));
    chat.updated_at = Timestamp(at);
    chat.title = format!("Chat {id}");
    chat.messages = (0..messages)
        .map(|n| {
            serde_json::from_value(serde_json::json!({
                "id": format!("{id}-{n}"), "role": if n % 2 == 0 {"user"} else {"assistant"},
                "author": "SOVRA", "timestamp": "Yesterday",
                "text": prose(dice, bytes / messages), "widgets": [],
            }))
            .unwrap()
        })
        .collect();
    chat
}

// ---------------------------------------------------------------- journal data

fn catalogue() -> ActionCatalogue {
    ActionCatalogue::new([ActionSpec {
        name: ActionName::from("notify.show"),
        sentence: vec![Phrase::Words("show a notification".into())],
        touches: "notifications on this computer".into(),
        sends_to: None,
        connection: None,
        inputs: BTreeMap::from([("message".to_owned(), InputSpec::required(Shape::Text))]),
        output: BTreeMap::new(),
        declared_class: Some(EffectClass::RepeatSafe),
        stricter: Vec::new(),
        undo: None,
    }])
}

fn definition() -> Definition {
    Definition {
        schema_version: SCHEMA_VERSION,
        id: WorkflowId::from("trial-flow"),
        title: "Trial".into(),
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
                action: ActionName::from("notify.show"),
                connection: None,
                inputs: BTreeMap::from([(
                    "message".to_owned(),
                    Input::Value(FlowValue::text("Hello")),
                )]),
            }),
            Step::Stop(StopStep {
                id: StepId::from("done"),
                message: Template::plain("All done."),
            }),
        ],
        limits: Limits::starter(),
        editor: EditorOnly::default(),
    }
}

async fn journal(store: &SurrealStore, number: usize) {
    let definition = definition();
    let run = RunId::from(format!("run-{number}").as_str());
    let trigger = TriggerEventId::by_hand(&format!("press-{number}"));
    let started = start(
        &definition,
        &catalogue(),
        run.clone(),
        trigger.clone(),
        BTreeMap::new(),
        StartedBy::ByHand {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            chat: None,
        },
    )
    .unwrap();
    let mut clock = 1_000 + number as i64;
    let mut state = RunState::default();
    let first = state.entry(1, Timestamp(clock), started);
    state.apply(&first).unwrap();
    store
        .start_run(&definition.id, &trigger, &run, first, RunIndex::of(&state))
        .await
        .unwrap();
    let mut events: Vec<RunEvent> = Vec::new();
    for round in 0..number % 3 + 1 {
        for effect in next(&state, &definition, Timestamp(clock)).unwrap() {
            events.push(effect.event());
            if let Effect::OpenWait { wait } = &effect
                && round < number % 3
            {
                events.push(RunEvent::WaitAnswered {
                    wait: wait.wait.clone(),
                    by: Who::Me,
                    from: ActedFrom::ThisComputer,
                    answer: Answer::Yes,
                    content: wait.content,
                });
            }
        }
        for event in events.drain(..) {
            clock += 1;
            let line = state.entry(1, Timestamp(clock), event);
            state.apply(&line).unwrap();
            store
                .append(&run, line, RunIndex::of(&state))
                .await
                .unwrap();
        }
    }
}

// ---------------------------------------------------------------- commands

/// Fills a store with every kind of record. `size` scales it.
async fn make(dir: &str, size: usize, hang: bool) {
    let begun = Instant::now();
    let store = SurrealStore::open(StoreConfig::on_disk(dir)).await.unwrap();
    let mut dice = Dice(0x5eed_1234_abcd_0001);
    for n in 0..size {
        let bytes = 500 + (dice.roll() % 40_000) as usize;
        let mut chat = thread(&format!("chat-{n}"), n as i64, 6, bytes, &mut dice);
        store.save_chat_thread(&chat).await.unwrap();
        if n % 3 == 0 {
            chat.pinned = n % 2 == 0;
            chat.title.push_str(" (renamed)");
            store.save_chat_thread(&chat).await.unwrap();
        }
    }
    let mut facts = Vec::new();
    for n in 0..size * 2 {
        let content = format!("Fact {n}: {}", prose(&mut dice, 80));
        let source = store
            .record_episode(NewEpisode {
                session_id: format!("chat-{}", n % size),
                kind: EpisodeKind::UserMessage,
                content: content.clone(),
                occurred_at: Timestamp(1_000 + n as i64),
            })
            .await
            .unwrap();
        let replaces = (n % 10 == 9).then(|| facts.last().cloned()).flatten();
        let id = store
            .save_fact(NewFact {
                content,
                entities: vec![format!("Person {}", n % 40), "Lisbon".into()],
                embedding: None,
                source: Some(source),
                valid_at: Some(Timestamp(n as i64)),
                replaces,
            })
            .await
            .unwrap();
        facts.push(id);
    }
    let setting = store
        .configure_memory_semantics(Some(helper()))
        .await
        .unwrap()
        .setting
        .unwrap();
    for ids in facts.chunks(8) {
        let policy = store.memory_policy().await.unwrap();
        let wanted: BTreeSet<String> = store
            .memory_embedding_inputs(&setting, ids)
            .await
            .unwrap()
            .into_iter()
            .map(|input| input.fact_id.0)
            .collect();
        let vectors: Vec<MemoryVector> = ids
            .iter()
            .filter(|id| wanted.contains(&id.0))
            .map(|id| MemoryVector {
                fact_id: id.clone(),
                vector: EmbeddingVector::new(unit_vector(&mut dice)).unwrap(),
            })
            .collect();
        if !vectors.is_empty() {
            store
                .commit_memory_vectors(&setting, policy, vectors)
                .await
                .unwrap();
        }
    }
    for n in 0..size / 2 {
        let mut art = Artifact::from_draft(
            format!("art-{n}"),
            ArtifactDraft {
                title: format!("Saved {n}"),
                kind: ArtifactKind::Note,
                language: String::new(),
                content: prose(&mut dice, 3_000 + (n % 7) * 2_000),
                source: ArtifactSource::default(),
            },
            Timestamp(n as i64),
        );
        store.save_artifact(&art).await.unwrap();
        if n % 4 == 0 {
            art.edit(
                "Edited",
                &prose(&mut dice, 2_500),
                Timestamp(9_000 + n as i64),
            );
            store.save_artifact(&art).await.unwrap();
        }
    }
    store
        .save_team(&sovra_core::teams::default_team())
        .await
        .unwrap();
    for n in 0..size / 2 {
        journal(&store, n).await;
    }
    println!(
        "made size={size} in {:.1}s disk={:.1}MiB",
        begun.elapsed().as_secs_f64(),
        folder_size(Path::new(dir)) as f64 / 1_048_576.0
    );
    std::io::stdout().flush().unwrap();
    if hang {
        // Whoever started this kills it here, with everything confirmed and nothing closed.
        println!("READY");
        std::io::stdout().flush().unwrap();
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
    drop(store);
    tokio::time::sleep(Duration::from_secs(4)).await;
}

fn helper() -> MemorySearchHelper {
    MemorySearchHelper::BuiltIn {
        model: "trial@1".into(),
    }
}

/// One value as text that is the same in both builds.
fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Number(Number::Int(n)) => out.push_str(&format!("i{n}")),
        Value::Number(Number::Float(n)) => out.push_str(&format!("f{:016x}", n.to_bits())),
        Value::Number(Number::Decimal(n)) => out.push_str(&format!("d{n}")),
        Value::String(text) => out.push_str(&format!("{text:?}")),
        Value::Array(items) => {
            out.push('[');
            for item in items.iter() {
                canonical(item, out);
                out.push(',');
            }
            out.push(']');
        }
        Value::Object(fields) => {
            out.push('{');
            let sorted: BTreeMap<&String, &Value> = fields.iter().collect();
            for (name, field) in sorted {
                out.push_str(&format!("{name:?}:"));
                canonical(field, out);
                out.push(',');
            }
            out.push('}');
        }
        other => out.push_str(&other.to_sql()),
    }
}

/// Writes every record of every table, one per line and sorted.
async fn dump(db: &Db, out: &str) {
    let tables: Option<Object> = db
        .query("INFO FOR DB;")
        .await
        .unwrap()
        .check()
        .unwrap()
        .take("tables")
        .unwrap();
    let mut lines = Vec::new();
    for table in tables.unwrap().keys() {
        let rows: Value = db
            .query("SELECT * FROM type::table($t);")
            .bind(("t", table.clone()))
            .await
            .unwrap()
            .check()
            .unwrap()
            .take(0)
            .unwrap();
        let Value::Array(rows) = rows else {
            panic!("{table}: not a list")
        };
        println!("table {table} rows={}", rows.len());
        for row in rows.iter() {
            let mut line = format!("{table} ");
            canonical(row, &mut line);
            lines.push(line);
        }
    }
    lines.sort();
    std::fs::write(out, lines.join("\n")).unwrap();
    println!("dumped {} records", lines.len());
}

/// What the app would see: every reader the pages use, and every kind of search.
async fn check(dir: &str, out: &str) {
    let store = SurrealStore::open(StoreConfig::on_disk(dir)).await.unwrap();
    let mut lines = Vec::new();
    let chats = store.list_chat_threads(100_000).await.unwrap();
    lines.push(format!("chats {}", chats.len()));
    for chat in &chats {
        lines.push(serde_json::to_string(chat).unwrap());
    }
    let art = store.list_artifacts().await.unwrap();
    lines.push(format!("artifacts {}", art.len()));
    for one in &art {
        lines.push(serde_json::to_string(one).unwrap());
    }
    let mut journals = 0;
    for n in 0.. {
        let run = RunId::from(format!("run-{n}").as_str());
        let Ok(stored) = store.load(&run).await else {
            break;
        };
        let Ok(state) = stored.state() else { break };
        if state.started_at().is_none() {
            break;
        }
        lines.push(format!("run-{n} {:?}", RunIndex::of(&state)));
        journals += 1;
    }
    lines.push(format!("journals sound {journals}"));
    lines.push(format!(
        "open waits {} in progress {}",
        store.open_waits().await.unwrap().len(),
        store.runs_in_progress().await.unwrap().len()
    ));
    for words in ["garden lisbon", "bicycle", "Straße", "winter kitchen"] {
        let mut query = RecallQuery::recent(10);
        query.text = Some(words.into());
        let hits = store.recall(query).await.unwrap();
        lines.push(format!(
            "text {words}: {:?}",
            hits.iter()
                .map(|hit| hit.fact.content[..12].to_owned())
                .collect::<Vec<_>>()
        ));
        let found = store
            .search_artifact_contents(words, sovra_core::knowledge_analysis::Language::English)
            .await
            .unwrap()
            .unwrap_or_default();
        lines.push(format!("saved work {words}: {} found", found.len()));
    }
    if let Some(setting) = store.memory_semantics().await.unwrap().setting {
        let mut dice = Dice(77);
        for n in 0..5 {
            let hits = store
                .semantic_memories(
                    &setting,
                    &EmbeddingVector::new(unit_vector(&mut dice)).unwrap(),
                    MemorySearch {
                        text: "anything".into(),
                        ..Default::default()
                    },
                    Timestamp(i64::MAX),
                )
                .await
                .unwrap();
            lines.push(format!(
                "vector {n}: {:?}",
                hits.iter()
                    .map(|hit| (hit.fact.content[..12].to_owned(), hit.similarity))
                    .collect::<Vec<_>>()
            ));
        }
    }
    let _unused: Option<(FactId, Embedding)> = None;
    std::fs::write(out, lines.join("\n")).unwrap();
    println!(
        "checked: chats {} saved work {} journals {journals}",
        chats.len(),
        art.len()
    );
}

/// Opens the store as the app does and says how long that took.
async fn open(dir: &str) {
    let (clock, used) = (Instant::now(), cpu());
    let store = match SurrealStore::open(StoreConfig::on_disk(dir)).await {
        Ok(store) => store,
        Err(error) => {
            println!(
                "REFUSED after {:.3}s: {error}",
                clock.elapsed().as_secs_f64()
            );
            return;
        }
    };
    println!(
        "open wall={:.3}s cpu={:.2}s anon={:.1}MiB",
        clock.elapsed().as_secs_f64(),
        cpu() - used,
        mib(status("RssAnon"))
    );
    std::io::stdout().flush().unwrap();
    drop(store);
    tokio::time::sleep(Duration::from_secs(3)).await;
}

/// 12,000 saves of chats that grow from 1 to 90 KB, over 300 chats, as the app saves them.
async fn bench(dir: &str) {
    let store = SurrealStore::open(StoreConfig::on_disk(dir)).await.unwrap();
    let mut dice = Dice(0xbead_0001);
    println!("start anon={:.1}MiB", mib(status("RssAnon")));
    let mut threads: Vec<ChatThread> = Vec::new();
    let mut spent = Vec::with_capacity(12_000);
    let (clock, used) = (Instant::now(), cpu());
    for round in 0..40_usize {
        threads.clear();
        for n in 0..300 {
            threads.push(thread(
                &format!("chat-{n}"),
                (round * 300 + n) as i64,
                4,
                1_000 + round * 2_280,
                &mut dice,
            ));
        }
        for chat in &threads {
            let one = Instant::now();
            store.save_chat_thread(chat).await.unwrap();
            spent.push(one.elapsed());
        }
        if round % 10 == 9 {
            println!(
                "saves={} anon={:.1}MiB disk={:.1}MiB",
                spent.len(),
                mib(status("RssAnon")),
                folder_size(Path::new(dir)) as f64 / 1_048_576.0
            );
        }
    }
    let total: Duration = spent.iter().sum();
    spent.sort();
    println!(
        "saves 12000 store_time={:.2}s with_making={:.2}s cpu={:.2}s median={:.2}ms p99={:.2}ms max={:.1}ms",
        total.as_secs_f64(),
        clock.elapsed().as_secs_f64(),
        cpu() - used,
        spent[6_000].as_secs_f64() * 1e3,
        spent[11_880].as_secs_f64() * 1e3,
        spent[11_999].as_secs_f64() * 1e3
    );
    threads.clear();
    threads.shrink_to_fit();
    read_all(&store, dir, "same process").await;
    drop(store);
    tokio::time::sleep(Duration::from_secs(5)).await;
    println!(
        "closed disk={:.1}MiB",
        folder_size(Path::new(dir)) as f64 / 1_048_576.0
    );
}

async fn read_all(store: &SurrealStore, dir: &str, when: &str) {
    let clock = Instant::now();
    let mut bytes = 0;
    for n in 0..300 {
        let chat = store
            .chat_thread(&format!("chat-{n}"))
            .await
            .unwrap()
            .unwrap();
        bytes += chat.messages.iter().map(|m| m.text.len()).sum::<usize>();
    }
    let each = clock.elapsed();
    let clock = Instant::now();
    let listed = store.list_chat_threads(300).await.unwrap().len();
    println!(
        "read ({when}) 300 one by one={:.1}ms bytes={bytes} list of {listed}={:.1}ms",
        each.as_secs_f64() * 1e3,
        clock.elapsed().as_secs_f64() * 1e3
    );
    tokio::time::sleep(Duration::from_secs(3)).await;
    println!(
        "held ({when}) anon={:.1}MiB rss={:.1}MiB peak={:.1}MiB disk={:.1}MiB",
        mib(status("RssAnon")),
        mib(status("VmRSS")),
        mib(status("VmHWM")),
        folder_size(Path::new(dir)) as f64 / 1_048_576.0
    );
}

/// How long the reads behind the pages take: the middle of 21 tries each.
async fn pages(dir: &str) {
    let store = SurrealStore::open(StoreConfig::on_disk(dir)).await.unwrap();
    let mut times: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    let mut dice = Dice(5);
    let setting = store.memory_semantics().await.unwrap().setting;
    for _ in 0..21 {
        let clock = Instant::now();
        store.list_chat_threads(50).await.unwrap();
        let mut note = |name, clock: Instant| {
            times
                .entry(name)
                .or_default()
                .push(clock.elapsed().as_secs_f64() * 1e3);
        };
        note("50 newest chats", clock);
        let clock = Instant::now();
        store
            .list_memories(sovra_core::MemoryListQuery {
                limit: 50,
                ..Default::default()
            })
            .await
            .unwrap();
        note("page of 50 details", clock);
        let clock = Instant::now();
        let mut query = RecallQuery::recent(10);
        query.text = Some("winter kitchen lisbon".into());
        store.recall(query).await.unwrap();
        note("search details by words", clock);
        let clock = Instant::now();
        store
            .search_artifact_contents(
                "winter kitchen",
                sovra_core::knowledge_analysis::Language::English,
            )
            .await
            .unwrap();
        note("search saved work", clock);
        if let Some(setting) = &setting {
            let vector = EmbeddingVector::new(unit_vector(&mut dice)).unwrap();
            let clock = Instant::now();
            store
                .semantic_memories(
                    setting,
                    &vector,
                    MemorySearch {
                        text: "anything".into(),
                        ..Default::default()
                    },
                    Timestamp(i64::MAX),
                )
                .await
                .unwrap();
            note("search details by meaning", clock);
        }
        let clock = Instant::now();
        store
            .list_runs(&WorkflowId::from("trial-flow"), 20, None)
            .await
            .unwrap();
        note("20 newest runs", clock);
    }
    for (name, mut tries) in times {
        tries.sort_by(f64::total_cmp);
        println!("{name}: {:.2} ms", tries[tries.len() / 2]);
    }
    println!("held anon={:.1}MiB", mib(status("RssAnon")));
}

/// Builds every index again, as the upgrade guide asks for speed.
async fn rebuild(dir: &str) {
    let db = open_raw(dir, 0, 0).await.unwrap();
    let info: Option<Object> = db
        .query("INFO FOR DB;")
        .await
        .unwrap()
        .take("tables")
        .unwrap();
    let clock = Instant::now();
    let mut done = 0;
    for table in info.unwrap().keys() {
        let indexes: Option<Object> = db
            .query(format!("INFO FOR TABLE {table};"))
            .await
            .unwrap()
            .take("indexes")
            .unwrap();
        for index in indexes.unwrap_or_default().keys() {
            db.query(format!("REBUILD INDEX {index} ON {table};"))
                .await
                .unwrap()
                .check()
                .unwrap();
            done += 1;
        }
    }
    println!(
        "rebuilt {done} indexes in {:.1}s",
        clock.elapsed().as_secs_f64()
    );
    drop(db);
    tokio::time::sleep(Duration::from_secs(4)).await;
}

async fn reopen(dir: &str) {
    let (clock, used) = (Instant::now(), cpu());
    let store = SurrealStore::open(StoreConfig::on_disk(dir)).await.unwrap();
    println!(
        "reopen wall={:.3}s cpu={:.2}s anon={:.1}MiB",
        clock.elapsed().as_secs_f64(),
        cpu() - used,
        mib(status("RssAnon"))
    );
    read_all(&store, dir, "after reopening").await;
}

/// Saves numbered records from four writers and says each number once it is confirmed.
async fn write_until_killed(dir: &str, memtable: u64) {
    let db = open_raw(dir, memtable, 0).await.unwrap();
    db.query("DEFINE TABLE OVERWRITE n SCHEMALESS;")
        .await
        .unwrap()
        .check()
        .unwrap();
    let mut writers = Vec::new();
    for lane in 0..4_u64 {
        let db = db.clone();
        writers.push(tokio::spawn(async move {
            let newest: Option<i64> = db
                .query("RETURN array::max((SELECT VALUE number FROM n WHERE lane = $lane));")
                .bind(("lane", lane as i64))
                .await
                .unwrap()
                .take(0)
                .unwrap_or(None);
            let mut number = newest.map_or(0, |n| n + 1);
            let mut dice = Dice(lane + 99);
            loop {
                let size = 200 + (dice.roll() % 12_000) as usize;
                db.query("CREATE type::record('n', [$lane, $number]) SET lane = $lane, number = $number, text = $text RETURN NONE;")
                    .bind(("lane", lane as i64))
                    .bind(("number", number))
                    .bind(("text", prose(&mut dice, size)))
                    .await
                    .unwrap()
                    .check()
                    .unwrap();
                let mut out = std::io::stdout().lock();
                writeln!(out, "ok {lane} {number} end").unwrap();
                out.flush().unwrap();
                number += 1;
            }
        }));
    }
    for writer in writers {
        writer.await.unwrap();
    }
}

/// Lists every numbered record the store holds.
async fn numbers(dir: &str, memtable: u64) {
    let db = open_raw(dir, memtable, 0).await.unwrap();
    let rows: Vec<Vec<i64>> = db
        .query("SELECT VALUE [lane, number] FROM n WHERE string::len(text) > 0;")
        .await
        .unwrap()
        .check()
        .unwrap()
        .take(0)
        .unwrap();
    let mut out = std::io::stdout().lock();
    for row in rows {
        writeln!(out, "has {} {} end", row[0], row[1]).unwrap();
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let at = |n: usize| args.get(n).map_or("", String::as_str);
    let number = |n: usize| at(n).parse::<u64>().unwrap_or(0);
    let dir = at(2);
    match at(1) {
        "make" => make(dir, number(3) as usize, at(4) == "hang").await,
        "dump" => {
            let begun = Instant::now();
            match open_raw(dir, number(4), 0).await {
                Ok(db) => {
                    println!("raw open {:.3}s", begun.elapsed().as_secs_f64());
                    dump(&db, at(3)).await;
                }
                Err(error) => println!("REFUSED: {error}"),
            }
        }
        "export" => {
            let db = open_raw(dir, 0, 0).await.unwrap();
            db.export(at(3)).await.unwrap();
        }
        "import" => {
            // As an encrypted store is read back: one text, into a database in memory.
            let db = surrealdb::engine::any::connect("mem://").await.unwrap();
            db.use_ns("sovra").use_db("memory").await.unwrap();
            let sql = std::fs::read_to_string(at(3)).unwrap();
            let begun = Instant::now();
            let mut answer = db.query(sql).await.unwrap();
            let wrong = answer.take_errors();
            println!(
                "import {:.2}s errors={} {:?}",
                begun.elapsed().as_secs_f64(),
                wrong.len(),
                wrong.into_iter().take(3).collect::<Vec<_>>()
            );
            if !at(4).is_empty() {
                dump(&db, at(4)).await;
            }
        }
        "plain" => {
            // Without the opt-in: what the engine says to a 3.x folder.
            let answer =
                surrealdb::engine::any::connect(format!("surrealkv://{dir}?sync=every")).await;
            println!(
                "{}",
                answer.map_or_else(|error| format!("REFUSED: {error}"), |_| "opened".into())
            );
        }
        "check" => check(dir, at(3)).await,
        "open" => open(dir).await,
        "bench" => bench(dir).await,
        "reopen" => reopen(dir).await,
        "pages" => pages(dir).await,
        "rebuild" => rebuild(dir).await,
        "write" => write_until_killed(dir, number(3)).await,
        "numbers" => numbers(dir, number(3)).await,
        other => println!("unknown command {other:?}"),
    }
}
