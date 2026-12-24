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

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sovra_core::MemoryError;
use sovra_core::records::RecordRow;
use surrealdb::types::SurrealValue;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::Instant;

use super::{StoreConfig, SurrealStore, backend};

/// The child test, as the test harness names it.
const CHILD_TEST: &str = "crash_durability_tests::crash_child_commits_until_killed";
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

impl Running {
    fn start(directory: &Path, shape: Shape) -> Self {
        let program = std::env::current_exe().expect("the test binary knows its own path");
        let mut child = Command::new(program)
            .args(["--exact", CHILD_TEST, "--ignored", "--nocapture"])
            .env(DIRECTORY_VARIABLE, directory)
            .env(SHAPE_VARIABLE, shape.name())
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
async fn run_and_kill(directory: &Path, shape: Shape, moment: Moment, context: &str) -> Heard {
    let mut running = Running::start(directory, shape);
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
        let heard = run_and_kill(&directory, shape, moment, &context).await;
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
