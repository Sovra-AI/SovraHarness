//! Does a commit that has returned survive the process being killed?
//!
//! A workflow journal will rest on this store, so the answer is measured, not assumed.
//! Each test starts this same test binary again as a child process. The child opens an
//! on-disk store and commits numbered transactions, saying each number on its standard
//! output only after that commit call has returned. The parent kills the child at a
//! random moment, opens the same directory again and checks three things: every number
//! the child said is there, no number below the highest one is missing, and no
//! transaction is half there. The next round starts from that same directory, so a
//! store that has recovered many times is killed and recovered again. One round in
//! four skips the parent's check, so the next child recovers straight from a kill.
//!
//! What this cannot show: a killed process leaves the operating system's memory of
//! written files intact. Passing here proves survival of a crash of Sovra, not of a
//! power cut or an operating-system crash. Those need a machine that can be switched
//! off mid-write.
//!
//! The scratch directory comes from `std::env::temp_dir()`. Where that is kept in
//! memory (a `tmpfs` `/tmp`), set `TMPDIR` to a folder on a real disk so that syncing
//! a file to disk does real work.
//!
//! The last tests here do the same to workflow journals, through the adapter a
//! workflow driver uses: see [`journals_survive_kills`].

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sovra_core::records::RecordRow;
use sovra_core::workflows::{
    ActedFrom, ActionCatalogue, Answer, Asked, Choice, Definition, MAX_RUNS_LISTED, Occurrence,
    RunEvent, RunId, RunIndex, RunListing, RunState, RunSummary, StartClaim, StartedBy, TimerRef,
    TriggerEventId, Value, Who, WorkflowError, WorkflowStore, next, start, start_trial,
};
use sovra_core::{MemoryError, Timestamp};
use surrealdb::types::SurrealValue;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::Instant;

use super::workflows_tests::{catalogue, question_then_timer};
use super::{StoreConfig, SurrealStore, backend};

/// The child test, as the test harness names it.
const CHILD_TEST: &str = "crash_durability_tests::crash_child_commits_until_killed";
/// The child that writes workflow journals.
const JOURNAL_CHILD_TEST: &str =
    "crash_durability_tests::crash_child_appends_journals_until_killed";
/// What the journal child is handed in place of a shape's name.
const JOURNAL_TASK: &str = "journal";
/// Set only for the child: the store directory to write to.
const DIRECTORY_VARIABLE: &str = "SOVRA_CRASH_CHILD_DIRECTORY";
/// Set only for the child: which kind of transaction to commit.
const SHAPE_VARIABLE: &str = "SOVRA_CRASH_CHILD_SHAPE";
/// Starts every line the child says, so the test harness's own output is ignored.
const MARK: &str = "sovra-crash-child ";
/// Ends every line the child says, so a line cut short by the kill is never read as a number.
const END: &str = " end";

/// The record kind the one-record transactions are saved under.
const KIND: &str = "crash_probe";
/// Rows written by one several-row transaction.
const ROWS_PER_TRANSACTION: usize = 5;
/// Most text values are this long.
const SMALL_TEXT: usize = 96;
/// Every fifth transaction writes values this long. The engine moves values above
/// 4 KiB out of its main files, so both ways of storing a value are covered.
const LARGE_TEXT: usize = 6_000;

/// How long a child may take to say it is ready, or to reach the commit it is killed after.
const SIGN_OF_LIFE: Duration = Duration::from_secs(90);
/// How long to wait for a store that this process has just let go of to release its directory.
const RELEASE_WAIT: Duration = Duration::from_secs(60);
/// A child nobody kills stops by itself after this long.
const CHILD_LIFETIME: Duration = Duration::from_secs(180);

const SHORT_ROUNDS: u32 = 4;
const LONG_ROUNDS: u32 = 250;

/// What one transaction writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// One record, through `record_save`: the transaction company records use today.
    OneRecord,
    /// Several rows plus the pointer to the newest transaction, as a journal would
    /// append entries and move its head together.
    SeveralRows,
}

/// One row of a several-row transaction.
#[derive(Debug, Clone, SurrealValue)]
struct EntryRow {
    number: i64,
    part: i64,
    text: String,
}

#[derive(SurrealValue)]
struct SavedRecord {
    record_id: String,
    record_json: String,
}

/// The ordering column travels with the row so the engine sorts on a selected field.
#[derive(SurrealValue)]
struct NewestRecord {
    record_id: String,
    sort: String,
}

/// Everything a reopened store holds for one shape.
struct Found {
    /// Transaction number to the text of each of its rows, by part.
    transactions: BTreeMap<u64, BTreeMap<usize, String>>,
    /// The journal head, for the shape that keeps one.
    head: Option<u64>,
}

fn none() -> surrealdb::types::Object {
    surrealdb::types::Object::default()
}

fn signed(number: u64) -> i64 {
    i64::try_from(number).expect("transaction numbers stay small")
}

fn unsigned(number: i64) -> u64 {
    u64::try_from(number).expect("stored transaction numbers are never negative")
}

/// The text a row must hold. It is rebuilt from the numbers when the store is read
/// back, so a damaged or swapped value is noticed.
fn text_for(number: u64, part: usize) -> String {
    let length = if number.is_multiple_of(5) {
        LARGE_TEXT
    } else {
        SMALL_TEXT
    };
    format!("{number}/{part};")
        .chars()
        .cycle()
        .take(length)
        .collect()
}

fn record_id(number: u64) -> String {
    format!("{number:012}")
}

impl Shape {
    fn name(self) -> &'static str {
        match self {
            Self::OneRecord => "one-record",
            Self::SeveralRows => "several-rows",
        }
    }

    fn named(name: &str) -> Option<Self> {
        [Self::OneRecord, Self::SeveralRows]
            .into_iter()
            .find(|shape| shape.name() == name)
    }

    fn rows(self) -> usize {
        match self {
            Self::OneRecord => 1,
            Self::SeveralRows => ROWS_PER_TRANSACTION,
        }
    }

    async fn prepare(self, store: &SurrealStore) -> Result<(), MemoryError> {
        match self {
            Self::OneRecord => Ok(()),
            Self::SeveralRows => store
                .query(
                    "DEFINE TABLE OVERWRITE crash_probe_entry SCHEMALESS;
                     DEFINE TABLE OVERWRITE crash_probe_head SCHEMALESS;",
                    none(),
                )
                .await
                .map(drop),
        }
    }

    /// The highest transaction number the store holds.
    async fn newest(self, store: &SurrealStore) -> Result<Option<u64>, MemoryError> {
        match self {
            Self::OneRecord => {
                let rows: Vec<NewestRecord> = store
                    .query(
                        "SELECT record_id, sort FROM company_record WHERE kind = $kind ORDER BY sort DESC LIMIT 1;",
                        ("kind", KIND),
                    )
                    .await?
                    .take(0)
                    .map_err(|error| backend(&error))?;
                Ok(rows.first().map(|row| {
                    assert_eq!(row.record_id, row.sort);
                    row.record_id.parse().expect("probe record IDs are numbers")
                }))
            }
            Self::SeveralRows => {
                let head: Option<i64> = store
                    .query(
                        "SELECT VALUE newest FROM ONLY crash_probe_head:only;",
                        none(),
                    )
                    .await?
                    .take(0)
                    .map_err(|error| backend(&error))?;
                Ok(head.map(unsigned))
            }
        }
    }

    /// Commits transaction `number`. Returning `Ok` is the acknowledgement under test.
    async fn commit(self, store: &SurrealStore, number: u64) -> Result<(), MemoryError> {
        match self {
            Self::OneRecord => {
                let row = RecordRow {
                    kind: KIND.into(),
                    id: record_id(number),
                    revision: 1,
                    sort: record_id(number),
                    summary_json: format!("{{\"number\":{number}}}"),
                    record_json: text_for(number, 0),
                };
                store.record_save(&row, 0).await
            }
            Self::SeveralRows => {
                let rows: Vec<EntryRow> = (0..ROWS_PER_TRANSACTION)
                    .map(|part| EntryRow {
                        number: signed(number),
                        part: i64::try_from(part).expect("a handful of rows"),
                        text: text_for(number, part),
                    })
                    .collect();
                store
                    .query(
                        "BEGIN TRANSACTION;
                         FOR $row IN $rows {
                             CREATE type::record('crash_probe_entry', [$row.number, $row.part]) CONTENT $row;
                         };
                         UPSERT crash_probe_head:only SET newest = $number;
                         COMMIT TRANSACTION;",
                        ("rows", rows, "number", signed(number)),
                    )
                    .await
                    .map(drop)
            }
        }
    }

    async fn read_all(self, store: &SurrealStore) -> Result<Found, MemoryError> {
        let mut transactions: BTreeMap<u64, BTreeMap<usize, String>> = BTreeMap::new();
        match self {
            Self::OneRecord => {
                let rows: Vec<SavedRecord> = store
                    .query(
                        "SELECT record_id, record_json FROM company_record WHERE kind = $kind;",
                        ("kind", KIND),
                    )
                    .await?
                    .take(0)
                    .map_err(|error| backend(&error))?;
                for row in rows {
                    let number = row.record_id.parse().expect("probe record IDs are numbers");
                    let earlier = transactions
                        .entry(number)
                        .or_default()
                        .insert(0, row.record_json);
                    assert!(earlier.is_none(), "record {number} is stored twice");
                }
                Ok(Found {
                    transactions,
                    head: None,
                })
            }
            Self::SeveralRows => {
                let mut response = store
                    .query(
                        "SELECT number, part, text FROM crash_probe_entry;
                         SELECT VALUE newest FROM ONLY crash_probe_head:only;",
                        none(),
                    )
                    .await?;
                let rows: Vec<EntryRow> = response.take(0).map_err(|error| backend(&error))?;
                let head: Option<i64> = response.take(1).map_err(|error| backend(&error))?;
                for row in rows {
                    let number = unsigned(row.number);
                    let part = usize::try_from(row.part).expect("parts are never negative");
                    let earlier = transactions
                        .entry(number)
                        .or_default()
                        .insert(part, row.text);
                    assert!(
                        earlier.is_none(),
                        "row {part} of transaction {number} is stored twice"
                    );
                }
                Ok(Found {
                    transactions,
                    head: head.map(unsigned),
                })
            }
        }
    }
}

/// Opens the store the way the desktop does. Only "another process still holds this
/// directory" is waited out: the embedded engine lets go of its files a moment after
/// the last handle is dropped. Every other failure is returned at once.
async fn open_when_released(directory: &Path) -> Result<SurrealStore, MemoryError> {
    let give_up = Instant::now() + RELEASE_WAIT;
    loop {
        match SurrealStore::open(StoreConfig::on_disk(directory)).await {
            Err(MemoryError::Unavailable(text))
                if text.contains("already locked") && Instant::now() < give_up =>
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            opened => return opened,
        }
    }
}

/// Writes one line to standard output and flushes it. `false` means nobody is
/// listening any more, so the child stops.
fn say(what: &str) -> bool {
    let mut output = std::io::stdout().lock();
    writeln!(output, "{MARK}{what}{END}")
        .and_then(|()| output.flush())
        .is_ok()
}

#[expect(
    clippy::disallowed_methods,
    reason = "the child is this test binary started again; the environment is the only way to hand it its task"
)]
fn child_task() -> Option<(PathBuf, Shape)> {
    let directory = std::env::var(DIRECTORY_VARIABLE).ok()?;
    let shape = Shape::named(&std::env::var(SHAPE_VARIABLE).ok()?)?;
    Some((PathBuf::from(directory), shape))
}

/// The child process. It finds the newest transaction the store holds and continues
/// from the next number, until it is killed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "helper process started by the crash tests; does nothing when run on its own"]
async fn crash_child_commits_until_killed() {
    let Some((directory, shape)) = child_task() else {
        return;
    };
    let store = open_when_released(&directory)
        .await
        .expect("the child opens the store");
    shape
        .prepare(&store)
        .await
        .expect("the child prepares its tables");
    let mut next = shape
        .newest(&store)
        .await
        .expect("the child reads the newest transaction")
        .map_or(0, |newest| newest + 1);
    if !say(&format!("READY {next}")) {
        return;
    }
    let stop = Instant::now() + CHILD_LIFETIME;
    while Instant::now() < stop {
        shape
            .commit(&store, next)
            .await
            .expect("the child commits a transaction");
        // Only now, with the commit call back, is the number acknowledged.
        if !say(&format!("ACK {next}")) {
            return;
        }
        next += 1;
    }
}

/// A scratch directory that is removed when the test ends, passing or not.
struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let directory = std::env::temp_dir().join(format!(
            "sovra-crash-{label}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).expect("create the scratch directory");
        Self(directory)
    }

    fn store(&self) -> PathBuf {
        self.0.join("store")
    }

    /// Removes the directory once the store dropped a moment ago has finished closing;
    /// until then the engine may still be writing its last files into it.
    async fn remove(self) {
        let give_up = Instant::now() + RELEASE_WAIT;
        loop {
            drop(std::fs::remove_dir_all(&self.0));
            tokio::time::sleep(Duration::from_millis(50)).await;
            if !self.0.exists() || Instant::now() >= give_up {
                return;
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// A started child. Dropping it kills the child, so a failed assertion leaves no
/// process behind.
struct Running {
    child: Child,
    said: UnboundedReceiver<String>,
}

/// What a child is started to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Task {
    /// Commit numbered transactions of this shape.
    Commits(Shape),
    /// Drive workflow runs through the workflow port, one journal entry at a time.
    Journals,
}

impl Task {
    fn name(self) -> &'static str {
        match self {
            Self::Commits(shape) => shape.name(),
            Self::Journals => JOURNAL_TASK,
        }
    }

    fn child_test(self) -> &'static str {
        match self {
            Self::Commits(_) => CHILD_TEST,
            Self::Journals => JOURNAL_CHILD_TEST,
        }
    }
}

impl Running {
    fn start(directory: &Path, task: Task) -> Self {
        let program = std::env::current_exe().expect("the test binary knows its own path");
        let mut child = Command::new(program)
            .args(["--exact", task.child_test(), "--ignored", "--nocapture"])
            .env(DIRECTORY_VARIABLE, directory)
            .env(SHAPE_VARIABLE, task.name())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start the child process");
        let output = child.stdout.take().expect("the child's output is piped");
        let (sender, said) = unbounded_channel();
        // Ends by itself when the killed child's output closes.
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Self { child, said }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        drop(self.child.kill());
        drop(self.child.wait());
    }
}

/// What one child said before it died.
#[derive(Default)]
struct Heard {
    /// The number the child said it would commit first.
    ready: Option<u64>,
    acknowledged: Vec<u64>,
}

impl Heard {
    fn note(&mut self, line: &str) {
        let Some(said) = line
            .split_once(MARK)
            .and_then(|(_, said)| said.strip_suffix(END))
        else {
            return;
        };
        if let Some(number) = said.strip_prefix("READY ") {
            self.ready = number.parse().ok();
        } else if let Some(number) = said.strip_prefix("ACK ")
            && let Ok(number) = number.parse()
        {
            self.acknowledged.push(number);
        }
    }
}

/// When to kill the child.
#[derive(Debug, Clone, Copy)]
enum Moment {
    /// This long after it was started: usually while it is still opening the store
    /// and replaying what the last kill left behind.
    WhileOpening(Duration),
    /// This long after it said it was ready: anywhere in or between commits.
    WhileWriting(Duration),
    /// As soon as this many commits have been acknowledged: right after a commit returned.
    OnceAcknowledged(usize),
}

/// A small pseudo-random generator; the tests need varied timing, not a dependency.
struct Dice(u64);

impl Dice {
    fn seeded() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |since| since.as_nanos());
        let seed = u64::try_from(nanos % u128::from(u64::MAX)).unwrap_or(1)
            ^ (u64::from(std::process::id()) << 32);
        Self(seed | 1)
    }

    /// A number in `0..=most`.
    fn up_to(&mut self, most: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % (most + 1)
    }

    fn moment(&mut self) -> Moment {
        match self.up_to(7) {
            0 => Moment::WhileOpening(Duration::from_millis(self.up_to(400))),
            1..=3 => Moment::OnceAcknowledged(self.acknowledgements()),
            _ => Moment::WhileWriting(Duration::from_millis(self.up_to(120))),
        }
    }

    fn acknowledgements(&mut self) -> usize {
        usize::try_from(1 + self.up_to(29)).expect("a small count")
    }
}

/// Starts a child, kills it at `moment` and returns everything it said.
async fn run_and_kill(directory: &Path, task: Task, moment: Moment, context: &str) -> Heard {
    let mut running = Running::start(directory, task);
    let mut heard = Heard::default();
    let patience = Instant::now() + SIGN_OF_LIFE;
    let mut kill_at = match moment {
        Moment::WhileOpening(delay) => Some(Instant::now() + delay),
        Moment::WhileWriting(_) | Moment::OnceAcknowledged(_) => None,
    };
    loop {
        let wait = kill_at.unwrap_or(patience);
        let Ok(line) = tokio::time::timeout_at(wait, running.said.recv()).await else {
            assert!(
                kill_at.is_some(),
                "{context}: the child gave no sign of life in {SIGN_OF_LIFE:?}"
            );
            break;
        };
        let Some(line) = line else {
            let status = running.child.wait();
            panic!("{context}: the child stopped by itself before it was killed: {status:?}");
        };
        heard.note(&line);
        match moment {
            Moment::WhileWriting(delay) if kill_at.is_none() && heard.ready.is_some() => {
                kill_at = Some(Instant::now() + delay);
            }
            Moment::OnceAcknowledged(count) if heard.acknowledged.len() >= count => break,
            Moment::WhileOpening(_) | Moment::WhileWriting(_) | Moment::OnceAcknowledged(_) => {}
        }
    }
    // SIGKILL on Unix: the child gets no chance to flush, close or say goodbye.
    running
        .child
        .kill()
        .unwrap_or_else(|error| panic!("{context}: the child could not be killed: {error}"));
    drop(running.child.wait());
    // A commit that returned just before the kill may have been said and not yet read.
    while let Some(line) = running.said.recv().await {
        heard.note(&line);
    }
    heard
}

/// What the parent knows across rounds.
#[derive(Default)]
struct Ledger {
    /// Every number a child acknowledged.
    acknowledged: BTreeSet<u64>,
    /// Numbers at or above this cannot be in the store: each killed child can leave
    /// at most one commit that finished without being acknowledged.
    limit: u64,
    kills: u32,
    kills_before_ready: u32,
    checks: u32,
    /// Transactions found present and whole at the last check.
    verified: u64,
    /// Commits found in the store that were never acknowledged.
    unacknowledged: u64,
    /// Acknowledged transactions found again at the last check.
    found_again: usize,
}

impl Ledger {
    /// Folds in what one killed child said, checking what the child itself found
    /// when it opened the store.
    fn record(&mut self, heard: &Heard, context: &str) {
        self.kills += 1;
        let Some(first) = heard.ready else {
            assert!(
                heard.acknowledged.is_empty(),
                "{context}: a child acknowledged a commit before it was ready"
            );
            self.kills_before_ready += 1;
            return;
        };
        if let Some(highest) = self.acknowledged.last() {
            assert!(
                first > *highest,
                "{context}: after reopening, the child continued at {first}, so the acknowledged transaction {highest} was gone"
            );
        }
        assert!(
            first <= self.limit,
            "{context}: after reopening, the child continued at {first}, beyond anything that was ever committed (at most {})",
            self.limit
        );
        let mut expected = first;
        for number in &heard.acknowledged {
            assert_eq!(
                *number, expected,
                "{context}: the child acknowledged out of order"
            );
            expected += 1;
        }
        self.acknowledged.extend(&heard.acknowledged);
        // `expected` itself may have been committed without the child living to say so.
        self.limit = expected + 1;
    }

    /// Compares a reopened store with everything acknowledged so far.
    fn check(&mut self, shape: Shape, found: &Found, context: &str) {
        self.checks += 1;
        let lost: Vec<u64> = self
            .acknowledged
            .iter()
            .copied()
            .filter(|number| !found.transactions.contains_key(number))
            .collect();
        assert!(
            lost.is_empty(),
            "{context}: {} acknowledged transactions are missing after the kill, first {:?}",
            lost.len(),
            lost.first()
        );
        self.found_again = self.acknowledged.len() - lost.len();
        let count = u64::try_from(found.transactions.len()).expect("a countable store");
        for (expected, number) in (0..).zip(found.transactions.keys()) {
            assert_eq!(
                *number, expected,
                "{context}: transaction {expected} is missing below the highest one present"
            );
        }
        assert!(
            count <= self.limit,
            "{context}: the store holds {count} transactions but at most {} were ever committed",
            self.limit
        );
        for (number, parts) in &found.transactions {
            assert_eq!(
                parts.len(),
                shape.rows(),
                "{context}: transaction {number} is only partly there"
            );
            for (part, text) in parts {
                assert!(
                    *text == text_for(*number, *part),
                    "{context}: row {part} of transaction {number} came back changed"
                );
            }
        }
        if shape == Shape::SeveralRows {
            assert_eq!(
                found.head,
                count.checked_sub(1),
                "{context}: the journal head and its entries disagree"
            );
        }
        self.unacknowledged =
            count - u64::try_from(self.acknowledged.len()).expect("a countable ledger");
        self.verified = count;
        self.limit = count;
    }
}

/// Kills a writing child `rounds` times over one directory and checks the store.
async fn survive_kills(shape: Shape, rounds: u32) {
    let scratch = Scratch::new(shape.name());
    let directory = scratch.store();
    let mut dice = Dice::seeded();
    let mut ledger = Ledger::default();
    let started = Instant::now();
    for round in 1..=rounds {
        // The first round always gets commits acknowledged, so a short run checks something.
        let moment = if round == 1 {
            Moment::OnceAcknowledged(dice.acknowledgements())
        } else {
            dice.moment()
        };
        let context = format!("{} round {round} of {rounds}, {moment:?}", shape.name());
        let heard = run_and_kill(&directory, Task::Commits(shape), moment, &context).await;
        ledger.record(&heard, &context);
        // One round in four leaves the killed store as it is, so the next child
        // recovers from a kill and not from this process's orderly close.
        if round < rounds && dice.up_to(3) == 0 {
            continue;
        }
        let store = open_when_released(&directory)
            .await
            .unwrap_or_else(|error| panic!("{context}: the store did not reopen: {error}"));
        let found = shape.read_all(&store).await.unwrap_or_else(|error| {
            panic!("{context}: the reopened store could not be read: {error}")
        });
        drop(store);
        ledger.check(shape, &found, &context);
    }
    assert!(
        !ledger.acknowledged.is_empty(),
        "{}: no commit was ever acknowledged, so nothing was checked",
        shape.name()
    );
    println!(
        "{}: {} kills ({} before the child was ready), {} checks of the reopened store, \
         {} transactions acknowledged and {} of them found again, {} present and whole \
         ({} rows), {} committed without an acknowledgement, in {:.1?}",
        shape.name(),
        ledger.kills,
        ledger.kills_before_ready,
        ledger.checks,
        ledger.acknowledged.len(),
        ledger.found_again,
        ledger.verified,
        ledger.verified * u64::try_from(shape.rows()).expect("a handful of rows"),
        ledger.unacknowledged,
        started.elapsed(),
    );
    scratch.remove().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_acknowledged_record_survives_the_process_being_killed() {
    survive_kills(Shape::OneRecord, SHORT_ROUNDS).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_killed_transaction_of_several_rows_is_all_there_or_not_at_all() {
    survive_kills(Shape::SeveralRows, SHORT_ROUNDS).await;
}

/// Run with:
///
/// ```sh
/// TMPDIR=<a folder on a real disk> cargo nextest run -p sovra-store-surreal \
///     --run-ignored only --no-capture two_hundred_and_fifty_kills
/// ```
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "250 kill rounds take minutes; the command is in this test's doc comment"]
async fn two_hundred_and_fifty_kills_lose_no_acknowledged_record() {
    survive_kills(Shape::OneRecord, LONG_ROUNDS).await;
}

/// Run with the command on `two_hundred_and_fifty_kills_lose_no_acknowledged_record`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "250 kill rounds take minutes; the command is in the doc comment of the test above"]
async fn two_hundred_and_fifty_kills_leave_every_transaction_whole() {
    survive_kills(Shape::SeveralRows, LONG_ROUNDS).await;
}

/// A ledger that has heard transactions `0..acknowledged` acknowledged, and a store
/// holding the given transaction numbers with every row intact.
fn ledger_and_store(acknowledged: u64, present: &[u64], shape: Shape) -> (Ledger, Found) {
    let mut ledger = Ledger::default();
    ledger.record(
        &Heard {
            ready: Some(0),
            acknowledged: (0..acknowledged).collect(),
        },
        "made up",
    );
    let transactions = present
        .iter()
        .map(|number| {
            let rows = (0..shape.rows())
                .map(|part| (part, text_for(*number, part)))
                .collect();
            (*number, rows)
        })
        .collect();
    let head = match shape {
        Shape::OneRecord => None,
        Shape::SeveralRows => present.last().copied(),
    };
    (ledger, Found { transactions, head })
}

#[test]
fn the_check_accepts_one_commit_that_was_never_acknowledged() {
    let (mut ledger, found) = ledger_and_store(3, &[0, 1, 2, 3], Shape::SeveralRows);
    ledger.check(Shape::SeveralRows, &found, "made up");
    assert_eq!((ledger.found_again, ledger.unacknowledged), (3, 1));
}

#[test]
#[should_panic(expected = "1 acknowledged transactions are missing")]
fn the_check_notices_a_lost_acknowledged_transaction() {
    let (mut ledger, found) = ledger_and_store(3, &[0, 1], Shape::OneRecord);
    ledger.check(Shape::OneRecord, &found, "made up");
}

#[test]
#[should_panic(expected = "transaction 3 is missing below the highest one present")]
fn the_check_notices_a_gap() {
    let (mut ledger, found) = ledger_and_store(3, &[0, 1, 2, 4], Shape::OneRecord);
    ledger.check(Shape::OneRecord, &found, "made up");
}

#[test]
#[should_panic(expected = "transaction 2 is only partly there")]
fn the_check_notices_half_a_transaction() {
    let (mut ledger, mut found) = ledger_and_store(3, &[0, 1, 2], Shape::SeveralRows);
    found
        .transactions
        .get_mut(&2)
        .expect("transaction 2 was made up above")
        .remove(&4);
    ledger.check(Shape::SeveralRows, &found, "made up");
}

#[test]
#[should_panic(expected = "row 0 of transaction 1 came back changed")]
fn the_check_notices_a_changed_value() {
    let (mut ledger, mut found) = ledger_and_store(3, &[0, 1, 2], Shape::OneRecord);
    found
        .transactions
        .get_mut(&1)
        .expect("transaction 1 was made up above")
        .insert(0, "something else".into());
    ledger.check(Shape::OneRecord, &found, "made up");
}

#[test]
#[should_panic(expected = "the journal head and its entries disagree")]
fn the_check_notices_a_head_that_points_past_its_entries() {
    let (mut ledger, mut found) = ledger_and_store(3, &[0, 1, 2], Shape::SeveralRows);
    found.head = Some(3);
    ledger.check(Shape::SeveralRows, &found, "made up");
}

#[test]
#[should_panic(expected = "the acknowledged transaction 2 was gone")]
fn a_child_that_restarts_below_an_acknowledged_number_is_noticed() {
    let (mut ledger, _) = ledger_and_store(3, &[], Shape::OneRecord);
    ledger.record(
        &Heard {
            ready: Some(2),
            acknowledged: vec![],
        },
        "made up",
    );
}

/// The name of the `number`th run the journal children drive.
fn journal_run(number: u64) -> RunId {
    RunId::new(format!("run-{number}"))
}

/// Every fourth run the children drive is a trial run, so the list of runs
/// holds both kinds and the day's count has something to leave out.
fn journal_run_is_a_trial(number: u64) -> bool {
    number % 4 == 3
}

/// What the one action of a run gives back when it is written as entry
/// `number` of everything the children ever wrote. It is rebuilt from the
/// number when the store is read back, so a changed or swapped result shows.
fn journal_result(number: u64) -> Value {
    Value::record([
        ("number", Value::number(signed(number))),
        ("text", Value::text(text_for(number, 0))),
    ])
}

/// What a driver writes next for a run, with the time it writes it at. `None`
/// once the run has ended.
///
/// It is a whole driver with the world attached: where `next` has nothing to
/// do because a person or an action must move first, the person says yes at
/// once, the action finishes at once and the time comes at once. A step whose
/// run was killed in the middle is run again or asked about, as `next` says.
fn journal_step(
    state: &RunState,
    definition: &Definition,
    actions: &ActionCatalogue,
    number: u64,
    owner: u64,
    clock: i64,
    total: u64,
) -> Option<(RunEvent, i64)> {
    if state.position() == 0 {
        let press = format!("press-{number}");
        let started = if journal_run_is_a_trial(number) {
            start_trial(
                definition,
                actions,
                journal_run(number),
                &press,
                BTreeMap::new(),
                Who::Me,
                ActedFrom::ThisComputer,
            )
        } else {
            start(
                definition,
                actions,
                journal_run(number),
                TriggerEventId::by_hand(&press),
                BTreeMap::new(),
                StartedBy::ByHand {
                    by: Who::Me,
                    from: ActedFrom::ThisComputer,
                    chat: None,
                },
            )
        }
        .expect("the checker lets the journal workflow start");
        return Some((started, clock));
    }
    if !state.is_in_progress() {
        return None;
    }
    // A child that finds a run another child left takes it over first, so a
    // step that child had started is known to be interrupted.
    if state.owner() < owner {
        return Some((RunEvent::Resumed, clock));
    }
    let effects = next(state, definition, Timestamp(clock)).expect("the journal can be acted on");
    if let Some(effect) = effects.first() {
        return Some((effect.event(), clock));
    }
    if let Some(open) = state.open_waits().first() {
        let answer = match &open.asked {
            Asked::Question { .. } => Answer::Yes,
            Asked::CannotTell { choices, .. } | Asked::Failed { choices, .. } => Answer::Decision {
                choice: if choices.contains(&Choice::LeaveIt) {
                    Choice::LeaveIt
                } else {
                    *choices.first().expect("a question offers a choice")
                },
            },
        };
        let answered = RunEvent::WaitAnswered {
            wait: open.wait.clone(),
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            answer,
            content: open.content,
        };
        return Some((answered, clock));
    }
    let timers = state.pending_timers();
    for (timer, due_at) in &timers {
        match timer {
            // The action this driver started gives its result back.
            TimerRef::StepDeadline {
                step,
                occurrence,
                attempt,
            } => {
                let finished = RunEvent::StepFinished {
                    step: step.clone(),
                    occurrence: occurrence.clone(),
                    attempt: *attempt,
                    result: journal_result(total),
                };
                return Some((finished, clock));
            }
            // The time a **Wait** step waits for comes.
            TimerRef::Step {
                step,
                occurrence: _,
            } => {
                let fired = RunEvent::TimerFired {
                    step: step.clone(),
                    occurrence: Occurrence::default(),
                };
                return Some((fired, clock.max(due_at.0)));
            }
            TimerRef::Wait { .. } | TimerRef::RunTime => {}
        }
    }
    panic!("run {number} has nothing to do and nothing to wait for: {timers:?}");
}

#[derive(SurrealValue)]
struct EntryTotal {
    total: i64,
}

/// How many runs the store holds and how many entries their heads count
/// together, with the newest run's state and the time of its last entry.
///
/// Only the newest run is read back whole: it is the one the child carries on.
/// The parent reads every journal after a kill, so the child stays quick to
/// start however many runs there are, and is killed while it writes.
async fn journals_end(store: &SurrealStore) -> (u64, u64, RunState, i64) {
    let runs = store
        .count_runs(&question_then_timer().id)
        .await
        .expect("the child counts the runs");
    let totals: Vec<EntryTotal> = store
        .query(
            "SELECT math::sum(count) AS total FROM workflow_run GROUP ALL;",
            none(),
        )
        .await
        .expect("the child adds up the heads")
        .take(0)
        .expect("the child reads the sum of the heads");
    let total = totals.first().map_or(0, |row| unsigned(row.total));
    let Some(newest) = runs.checked_sub(1) else {
        return (0, total, RunState::default(), 0);
    };
    let stored = store
        .load(&journal_run(newest))
        .await
        .unwrap_or_else(|error| panic!("run {newest} could not be read: {error}"));
    let state = stored
        .state()
        .unwrap_or_else(|why| panic!("the journal of run {newest} is not sound: {why}"));
    let last = stored.entries.last().map_or(0, |entry| entry.at.0);
    (runs, total, state, last)
}

#[expect(
    clippy::disallowed_methods,
    reason = "the child is this test binary started again; the environment is the only way to hand it its task"
)]
fn journal_child_directory() -> Option<PathBuf> {
    let directory = std::env::var(DIRECTORY_VARIABLE).ok()?;
    (std::env::var(SHAPE_VARIABLE).ok()? == JOURNAL_TASK).then(|| PathBuf::from(directory))
}

/// The journal child. It takes an owner number, finds where the journals end,
/// and drives one run after another through the workflow port, saying the
/// number of each entry only after its write has returned, until it is killed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "helper process started by the crash tests; does nothing when run on its own"]
async fn crash_child_appends_journals_until_killed() {
    let Some(directory) = journal_child_directory() else {
        return;
    };
    let store = open_when_released(&directory)
        .await
        .expect("the child opens the store");
    let definition = question_then_timer();
    let actions = catalogue();
    let owner = store
        .next_owner()
        .await
        .expect("the child takes an owner number");
    // Reading the newest journal back through `load` is the child's own check
    // that it can carry on from what the last child left.
    let (runs, mut total, mut state, last) = journals_end(&store).await;
    // Every child before this one was killed, and none of their owner numbers
    // may come round again. A child that dies here stops the test.
    assert!(
        owner > state.owner(),
        "owner number {owner} was handed out after {} had written",
        state.owner()
    );
    let mut number = runs.saturating_sub(1);
    let mut clock = last + 1;
    if !say(&format!("READY {total}")) {
        return;
    }
    let stop = Instant::now() + CHILD_LIFETIME;
    while Instant::now() < stop {
        let Some((event, at)) =
            journal_step(&state, &definition, &actions, number, owner, clock, total)
        else {
            // This run has ended. The next one starts from nothing.
            number += 1;
            state = RunState::default();
            clock = 1_000;
            continue;
        };
        let entry = state.entry(owner, Timestamp(at), event);
        state
            .apply(&entry)
            .expect("the child writes only what the journal accepts");
        let index = RunIndex::of(&state);
        let run = journal_run(number);
        if entry.seq == 0 {
            // A trial's event has a name of its own, which the journal knows.
            let trigger = state
                .trigger()
                .cloned()
                .expect("a run that has started has its event");
            let claim = store
                .start_run(&definition.id, &trigger, &run, entry, index)
                .await
                .expect("the child starts a run");
            assert_eq!(claim, StartClaim::Started, "run {number} was already there");
        } else {
            store
                .append(&run, entry, index)
                .await
                .expect("the child appends an entry");
        }
        // Only now, with the write back, is the entry acknowledged.
        if !say(&format!("ACK {total}")) {
            return;
        }
        total += 1;
        clock = at + 1;
    }
}

/// What a reopened store holds of the journals the children wrote.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Journals {
    runs: u64,
    /// Runs that are trial runs.
    trials: u64,
    entries: u64,
    finished_runs: u64,
    take_overs: u64,
    /// Entries whose result was checked against the number it was written as.
    results: u64,
}

/// Reads every run back through the port and checks all of it: each journal's
/// chain and head with `workflows::load`, that the driver never wrote an entry
/// the journal refused, each numbered result, and that the store's index says
/// of every run exactly what its folded journal says.
async fn read_journals(store: &SurrealStore, context: &str) -> Journals {
    let definition = question_then_timer();
    let in_progress = store
        .runs_in_progress()
        .await
        .unwrap_or_else(|error| panic!("{context}: runs in progress could not be read: {error}"));
    let open_waits = store
        .open_waits()
        .await
        .unwrap_or_else(|error| panic!("{context}: open questions could not be read: {error}"));
    let timers = store
        .due_timers(Timestamp(i64::MAX))
        .await
        .unwrap_or_else(|error| panic!("{context}: timers could not be read: {error}"));
    // The list of runs, every page of it, as the store hands it out.
    let mut listed: Vec<RunListing> = Vec::new();
    loop {
        let before = listed.last().map(RunListing::cursor);
        let page = store
            .list_runs(&definition.id, MAX_RUNS_LISTED, before.as_ref())
            .await
            .unwrap_or_else(|error| panic!("{context}: the runs could not be listed: {error}"));
        if page.is_empty() {
            break;
        }
        listed.extend(page);
    }
    let listings: BTreeMap<&RunId, &RunListing> = listed
        .iter()
        .map(|listing| (&listing.run, listing))
        .collect();
    assert_eq!(
        listings.len(),
        listed.len(),
        "{context}: a run is listed twice"
    );
    // What the list should say, worked out from each journal as it is read.
    let mut expected: Vec<RunListing> = Vec::new();
    let mut found = Journals::default();
    // The children write one after another, so across every journal in the
    // order it was written the owner number never goes back.
    let mut owner = 0;
    loop {
        let run = journal_run(found.runs);
        let stored = match store.load(&run).await {
            Ok(stored) => stored,
            Err(WorkflowError::NotFound(_)) => break,
            Err(error) => panic!("{context}: {run} could not be read: {error}"),
        };
        // `StoredJournal::state` is `workflows::load`: the chain, then the head.
        let state = stored
            .state()
            .unwrap_or_else(|why| panic!("{context}: the journal of {run} does not verify: {why}"));
        assert!(
            state.rejected().is_empty(),
            "{context}: {run} holds entries its own journal refuses: {:?}",
            state.rejected()
        );
        assert_eq!(
            state.workflow(),
            Some(&definition.id),
            "{context}: {run} is a run of another workflow"
        );
        for entry in &stored.entries {
            assert!(
                entry.owner >= owner,
                "{context}: entry {} of {run} was written by owner {}, after owner {owner}",
                entry.seq,
                entry.owner
            );
            owner = entry.owner;
            match &entry.event {
                RunEvent::StepFinished { result, .. } => {
                    assert!(
                        *result == journal_result(found.entries + entry.seq),
                        "{context}: the result in entry {} of {run} came back changed",
                        entry.seq
                    );
                    found.results += 1;
                }
                RunEvent::Resumed => found.take_overs += 1,
                RunEvent::Started { .. }
                | RunEvent::StepPlanned(_)
                | RunEvent::StepFailed { .. }
                | RunEvent::OutcomeUnknown { .. }
                | RunEvent::RefusedByGate { .. }
                | RunEvent::WaitOpened(_)
                | RunEvent::WaitAnswered { .. }
                | RunEvent::WaitExpired { .. }
                | RunEvent::TimerSet(_)
                | RunEvent::TimerFired { .. }
                | RunEvent::UndoStarted(_)
                | RunEvent::UndoFinished { .. }
                | RunEvent::UndoFailed { .. }
                | RunEvent::LimitReached { .. }
                | RunEvent::Stopped { .. }
                | RunEvent::Finished { .. }
                | RunEvent::Would(_)
                | RunEvent::WaitCutShort { .. } => {}
            }
        }
        // The index was written in the transaction that wrote the last entry,
        // so it is the index of exactly this state, whenever the kill came.
        let index = RunIndex::of(&state);
        let listing = listings.get(&run).copied();
        let stored_index = RunIndex {
            in_progress: in_progress.iter().any(|(found, _)| *found == run),
            waits: open_waits
                .iter()
                .filter(|open| open.run == run)
                .map(|open| open.wait.clone())
                .collect(),
            timers: timers
                .iter()
                .filter(|due| due.run == run)
                .map(|due| (due.timer.clone(), due.due_at))
                .collect(),
            trial: listing.is_some_and(|listing| listing.trial),
            trigger: listing.map(|listing| listing.trigger.clone()),
            started_by: listing.and_then(|listing| listing.started_by.clone()),
            started_at: listing.map(|listing| listing.started_at),
            ended_at: listing.and_then(|listing| listing.ended_at),
            summary: listing.map_or(RunSummary::NotStarted, |listing| listing.summary.clone()),
        };
        assert!(
            stored_index == index,
            "{context}: the index of {run} is not the index of its journal: stored \
             {stored_index:?}, folded {index:?}"
        );
        assert_eq!(
            index.trial,
            journal_run_is_a_trial(found.runs),
            "{context}: {run} is the wrong kind of run"
        );
        if index.trial {
            found.trials += 1;
        }
        // What a list shows of this run, by the core's own rule.
        expected.extend(RunListing::of(&run, &index));
        if !index.in_progress {
            found.finished_runs += 1;
        }
        found.entries += stored.head.count;
        found.runs += 1;
    }
    // A child starts a run only when the one before it has ended.
    assert!(
        found.runs - found.finished_runs <= 1,
        "{context}: {} runs are unfinished at once",
        found.runs - found.finished_runs
    );
    // Nothing in the index belongs to a run that has no journal.
    let known = |run: &RunId| (0..found.runs).any(|number| journal_run(number) == *run);
    assert!(
        in_progress.iter().all(|(run, _)| known(run))
            && open_waits.iter().all(|open| known(&open.run))
            && timers.iter().all(|due| known(&due.run)),
        "{context}: the index names a run that has no journal"
    );
    // The list is the list of the journals as they stand: every run once, in
    // the port's order, each saying what its folded journal says. The runs
    // here all start at the same instant, so the order is the order of their
    // names as text ("run-10" before "run-9"), across every page.
    expected.sort_by(RunListing::newest_first);
    assert!(
        listed == expected,
        "{context}: the list of runs is not the list of the journals: listed {:?}, expected {:?}",
        listed
            .iter()
            .map(|run| run.run.as_str())
            .collect::<Vec<_>>(),
        expected
            .iter()
            .map(|run| run.run.as_str())
            .collect::<Vec<_>>()
    );
    let counted = store
        .count_runs(&definition.id)
        .await
        .unwrap_or_else(|error| panic!("{context}: runs could not be counted: {error}"));
    assert_eq!(
        counted, found.runs,
        "{context}: the count of runs and the journals disagree"
    );
    // The day's count leaves the trial runs out, and nothing else.
    let started = store
        .runs_started_since(&definition.id, Timestamp(i64::MIN))
        .await
        .unwrap_or_else(|error| panic!("{context}: runs could not be counted: {error}"));
    assert_eq!(
        u64::from(started),
        found.runs - found.trials,
        "{context}: the day's count and the journals disagree"
    );
    found
}

impl Ledger {
    /// The check for journals. Their entries are numbered in the order they
    /// were written, and `read_journals` has already shown that no journal has
    /// a gap, so "every acknowledged number is there" is "there are more
    /// entries than the highest acknowledged number".
    fn check_entries(&mut self, entries: u64, context: &str) {
        self.checks += 1;
        let lost: Vec<u64> = self
            .acknowledged
            .iter()
            .copied()
            .filter(|number| *number >= entries)
            .collect();
        assert!(
            lost.is_empty(),
            "{context}: {} acknowledged entries are missing after the kill, first {:?}",
            lost.len(),
            lost.first()
        );
        assert!(
            entries <= self.limit,
            "{context}: the store holds {entries} entries but at most {} were ever written",
            self.limit
        );
        self.found_again = self.acknowledged.len();
        self.unacknowledged =
            entries - u64::try_from(self.acknowledged.len()).expect("a countable ledger");
        self.verified = entries;
        self.limit = entries;
    }
}

/// Kills a child that is driving workflow runs `rounds` times over one folder.
///
/// The child writes through the adapter a workflow driver uses: it takes an
/// owner number, starts a run, and appends each entry `next` asks for with the
/// index of the state it leads to. A run here is a question, an action, a wait
/// and a stop, so its index gains and loses a question and three kinds of
/// timer along the way. After a kill the next child takes the unfinished run
/// over and carries on. Every fourth run is a trial run.
///
/// **What this proves.** After each kill the store reopens, and:
///
/// - every entry a child acknowledged is there;
/// - every journal verifies with `workflows::load`: no gap, no repeated or
///   changed entry, and a head that matches its last entry;
/// - no entry is half there: the index the store answers from is the index of
///   the journal as it stands, so the entry, the head and the index of each
///   write went in together or not at all;
/// - the list of runs, read page by page, is the list of those journals: every
///   run once, in the port's order, each saying where its journal stands, with
///   the trial runs marked, counted in the list and left out of the day's
///   count;
/// - at most one write that was never acknowledged is there after each kill;
/// - the next child, which reads the newest journal back before it writes,
///   carries on from its head with a higher owner number than any before it.
///
/// **What it cannot prove.** A killed process leaves the operating system's
/// memory of written files intact, so this is survival of a crash of Sovra, not
/// of a power cut or an operating-system crash; neither is tested anywhere. For
/// the same reason it cannot tell whether a commit waited for the disk. As a
/// control, the 250-kill variant was run once with the address changed to
/// `sync=never`: it passed, with all 3,830 acknowledged entries found again.
/// So this test does not show that `sync=every` is in force. That is stated in
/// `StoreConfig::address` and checked where the engine reports what it opened
/// with.
async fn journals_survive_kills(rounds: u32) {
    let scratch = Scratch::new(JOURNAL_TASK);
    let directory = scratch.store();
    let mut dice = Dice::seeded();
    let mut ledger = Ledger::default();
    let mut found = Journals::default();
    let started = Instant::now();
    for round in 1..=rounds {
        // The first round always gets entries acknowledged, so a short run checks something.
        let moment = if round == 1 {
            Moment::OnceAcknowledged(dice.acknowledgements())
        } else {
            dice.moment()
        };
        let context = format!("journals round {round} of {rounds}, {moment:?}");
        let heard = run_and_kill(&directory, Task::Journals, moment, &context).await;
        ledger.record(&heard, &context);
        // One round in four leaves the killed store as it is, so the next child
        // recovers from a kill and not from this process's orderly close.
        if round < rounds && dice.up_to(3) == 0 {
            continue;
        }
        let store = open_when_released(&directory)
            .await
            .unwrap_or_else(|error| panic!("{context}: the store did not reopen: {error}"));
        found = read_journals(&store, &context).await;
        drop(store);
        ledger.check_entries(found.entries, &context);
    }
    assert!(
        !ledger.acknowledged.is_empty(),
        "journals: no entry was ever acknowledged, so nothing was checked"
    );
    println!(
        "journals: {} kills ({} before the child was ready), {} checks of the reopened store, \
         {} entries acknowledged and {} of them found again, {} entries present in {} runs \
         ({} of them trial runs, {} finished), every journal verified and the list of runs \
         the list of the journals, {} take-overs, {} numbered results checked, \
         {} written without an acknowledgement, in {:.1?}",
        ledger.kills,
        ledger.kills_before_ready,
        ledger.checks,
        ledger.acknowledged.len(),
        ledger.found_again,
        ledger.verified,
        found.runs,
        found.trials,
        found.finished_runs,
        found.take_overs,
        found.results,
        ledger.unacknowledged,
        started.elapsed(),
    );
    scratch.remove().await;
}

/// See [`journals_survive_kills`] for what this proves and what it cannot.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_acknowledged_journal_entry_survives_the_process_being_killed() {
    journals_survive_kills(SHORT_ROUNDS).await;
}

/// See [`journals_survive_kills`] for what this proves and what it cannot. Run with:
///
/// ```sh
/// TMPDIR=<a folder on a real disk> cargo nextest run -p sovra-store-surreal \
///     --run-ignored only --no-capture two_hundred_and_fifty_kills
/// ```
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "250 kill rounds take minutes; the command is in this test's doc comment"]
async fn two_hundred_and_fifty_kills_lose_no_acknowledged_journal_entry() {
    journals_survive_kills(LONG_ROUNDS).await;
}

#[test]
fn the_journal_check_accepts_one_entry_that_was_never_acknowledged() {
    let (mut ledger, _) = ledger_and_store(3, &[], Shape::OneRecord);
    ledger.check_entries(4, "made up");
    assert_eq!((ledger.found_again, ledger.unacknowledged), (3, 1));
}

#[test]
#[should_panic(expected = "1 acknowledged entries are missing")]
fn the_journal_check_notices_a_lost_acknowledged_entry() {
    let (mut ledger, _) = ledger_and_store(3, &[], Shape::OneRecord);
    ledger.check_entries(2, "made up");
}

#[test]
#[should_panic(expected = "at most 4 were ever written")]
fn the_journal_check_notices_entries_nobody_wrote() {
    let (mut ledger, _) = ledger_and_store(3, &[], Shape::OneRecord);
    ledger.check_entries(5, "made up");
}

/// The driver the journal child uses finishes a run by itself, and takes one
/// over after a kill at every position, with nothing but the journal.
#[test]
fn the_journal_driver_finishes_a_run_from_any_position() {
    let definition = question_then_timer();
    let actions = catalogue();
    // A real run, and one of the runs the children drive as a trial.
    for (number, trial) in [(0, false), (3, true)] {
        assert_eq!(journal_run_is_a_trial(number), trial);
        let drive = |state: &mut RunState, owner: u64, clock: &mut i64, entries: &mut u64| {
            let mut written = 0;
            while let Some((event, at)) = journal_step(
                state,
                &definition,
                &actions,
                number,
                owner,
                *clock,
                *entries,
            ) {
                let entry = state.entry(owner, Timestamp(at), event);
                state.apply(&entry).expect("the journal accepts it");
                *clock = at + 1;
                *entries += 1;
                written += 1;
                assert!(written < 100, "the run never ends");
            }
            written
        };
        let mut whole = RunState::default();
        let length = drive(&mut whole, 1, &mut 1_000, &mut 0);
        assert_eq!(whole.rejected(), []);
        assert_eq!(whole.is_trial(), trial);
        assert!(!whole.is_in_progress());
        if !trial {
            assert_eq!(length, 8);
        }

        // Killed after each entry in turn, then taken over by the next owner.
        for cut in 1..length {
            let mut state = RunState::default();
            let mut clock = 1_000;
            let mut entries = 0;
            for _ in 0..cut {
                let (event, at) =
                    journal_step(&state, &definition, &actions, number, 1, clock, entries)
                        .expect("the run is not over yet");
                let entry = state.entry(1, Timestamp(at), event);
                state.apply(&entry).expect("the journal accepts it");
                clock = at + 1;
                entries += 1;
            }
            drive(&mut state, 2, &mut clock, &mut entries);
            assert!(!state.is_in_progress(), "run {number}, cut {cut}");
            assert!(state.rejected().is_empty(), "run {number}, cut {cut}");
            assert!(state.damage().is_none(), "run {number}, cut {cut}");
            assert_eq!(state.is_trial(), trial, "run {number}, cut {cut}");
        }
    }
}
