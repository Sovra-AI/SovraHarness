//! The [`WorkflowStore`] port on `SurrealDB`: where workflow runs are kept.
//!
//! Owns six tables. `workflow_entry` is the journal, one row for each entry.
//! `workflow_run` is one row for each run: the journal's head (how many entries,
//! the hash of the last), the highest owner on any entry, and the parts of the
//! run's index that are one value each: whether it is still going, whether it
//! is a trial, the event that started it, when it started and ended, and what a
//! list of runs says of it. `workflow_wait` and `workflow_timer` are the rest of
//! the index. All of it is replaced whole with every entry. `workflow_trigger`
//! records which event started which run, and `workflow_counter` hands out
//! owner numbers.
//!
//! A workflow's runs are listed and counted from `workflow_run` alone, through
//! an index on the workflow, the start and a key made from the run's name
//! ([`order_key`]). No journal is read for it.
//!
//! Every write is one transaction: the entry, the head and the index reach the
//! disk together or not at all, and the checks that refuse an entry run inside
//! that same transaction. Two writers racing for one position touch the same
//! rows, so the engine lets one commit and the other is run again and refused.
//!
//! A run is forgotten in one transaction too: its entries, its questions, its
//! timers and its row. Its row in `workflow_trigger` stays, so the event that
//! started it never starts another run.
//!
//! **An entry is kept as the text of its JSON, never as database values.** The
//! database has its own numbers, tells "missing" from "null" in its own way and
//! keeps the names of a row in its own order. A journal entry is named by the
//! hash of its exact content, so any of those would change what the entry is.
//! Text comes back byte for byte. Before an entry is written it is read back
//! from that text and its hash compared, so nothing that could not be read
//! again is ever stored.
//!
//! This adapter decides nothing about a run: the index it writes is the one it
//! is given. It folds a journal in one place only, when a folder is opened
//! whose rows were written before a row held every part of the index. Each
//! such row is then given the index the core's own `RunIndex::of` works out
//! from its journal, once ([`SurrealStore::apply_workflow_schema`]).

use async_trait::async_trait;
use sovra_core::group::ContentHash;
use sovra_core::workflows::{
    DueTimer, EndedRun, Forget, Forgotten, JournalEntry, JournalHead, MAX_RUNS_LISTED, OpenWait,
    RunCursor, RunId, RunIndex, RunListing, RunSummary, StartClaim, StartedBy, StoredJournal,
    TimerRef, TriggerEventId, WaitOpened, WorkflowError, WorkflowId, WorkflowStore, fold,
};
use sovra_core::{MemoryError, Timestamp};
use surrealdb::IndexedResults;
use surrealdb::method::IntoVariables;
// `Value` is named by what `#[surreal(flatten)]` expands to.
use surrealdb::types::{SurrealValue, Value};

use crate::{SurrealStore, backend, schema, transaction_conflict};

/// The most one journal entry may take, counted as the bytes of the JSON text
/// it is kept as. A larger one is refused before anything is written.
///
/// The core bounds a step's result at `MAX_RESULT_BYTES` (256 KiB, counted as
/// its letters). Written as JSON that is at most about six times as much, when
/// every letter needs escaping, so every entry the core accepts fits with room
/// to spare. It is far below what the engine takes in one transaction, so an
/// entry is refused here in plain words and never fails obscurely further down.
pub const MAX_ENTRY_BYTES: usize = 4 * 1024 * 1024;

/// The most a run's index may take in one write: its open questions and its
/// timers together, as the JSON text they are kept as.
pub const MAX_INDEX_BYTES: usize = 4 * 1024 * 1024;

/// The longest name of a run, a workflow, an event or a question, in bytes.
/// They become keys of rows, which must stay small.
pub const MAX_NAME_BYTES: usize = 1024;

/// How often a write that lost to another writer is run again.
///
/// The loser of a race for one place in a journal, or for one event, is
/// refused on its next try, so those end at once. Only the owner counter is
/// one row that every caller writes: with eight callers at once a single try
/// loses seven times in eight, and eight tries in a row are lost one time in
/// three. A lost try costs little and means another writer did get through,
/// so this bound is never a wait on a database that is stuck.
const CONFLICT_TRIES: u32 = 256;

/// The most of the database's own words carried in an error. The statements
/// here never put an entry's content into an error, and this keeps it so
/// whatever the engine chooses to quote.
const ERROR_TEXT_BYTES: usize = 300;

/// The workflow tables. Outside `STATIC_SCHEMA` on purpose: changing that text
/// rebuilds every index over every stored memory at the next start, and these
/// tables have nothing to do with memory. They carry their own fingerprint in
/// `meta:workflow_schema` and are applied only when it differs.
///
/// A folder written by a Sovra that knew nothing of workflows gains them the
/// first time it is opened. A Sovra that knows nothing of them leaves them be.
const WORKFLOW_SCHEMA: &str = "
DEFINE TABLE OVERWRITE workflow_run SCHEMALESS;
DEFINE INDEX OVERWRITE workflow_run_in_progress ON workflow_run FIELDS in_progress;
DEFINE INDEX OVERWRITE workflow_run_started ON workflow_run FIELDS workflow, trial, started_at;
DEFINE INDEX OVERWRITE workflow_run_listed ON workflow_run FIELDS workflow, listed, started_at, run_key;

DEFINE TABLE OVERWRITE workflow_entry SCHEMALESS;
DEFINE INDEX OVERWRITE workflow_entry_place ON workflow_entry FIELDS run, position UNIQUE;

DEFINE TABLE OVERWRITE workflow_trigger SCHEMALESS;

DEFINE TABLE OVERWRITE workflow_wait SCHEMALESS;
DEFINE INDEX OVERWRITE workflow_wait_run ON workflow_wait FIELDS run;

DEFINE TABLE OVERWRITE workflow_timer SCHEMALESS;
DEFINE INDEX OVERWRITE workflow_timer_run ON workflow_timer FIELDS run;
DEFINE INDEX OVERWRITE workflow_timer_due ON workflow_timer FIELDS due_at;

DEFINE TABLE OVERWRITE workflow_counter SCHEMALESS;
";

/// Starts every refusal a transaction throws, so it is told apart from any
/// error the database raises by itself.
const REFUSED: &str = "sovra-workflow/";

/// Starts a run: the event is claimed and the first entry written together.
///
/// The order of the checks is the order a caller can act on: an event that was
/// already used is answered first, whatever else is wrong with this attempt.
///
/// A first entry is an entry written to an empty journal, so it is held to the
/// rule every other entry is: it names this run, it is entry 0 and it follows
/// nothing. A run that already has a journal is never written over.
const START_RUN: &str = "BEGIN TRANSACTION;
LET $claim = type::record('workflow_trigger', [$workflow, $trigger]);
IF record::exists($claim) { THROW 'sovra-workflow/already-used'; };
IF $entry_run != $run { THROW 'sovra-workflow/wrong-run'; };
LET $place = type::record('workflow_run', [$run]);
LET $count = (SELECT VALUE count FROM ONLY $place) ?? 0;
IF $count != $seq OR $prev != NONE { THROW string::concat('sovra-workflow/conflict/', <string> $count); };
CREATE $claim CONTENT { workflow: $workflow, trigger: $trigger, run: $run } RETURN NONE;
CREATE $place CONTENT { run: $run, run_key: $run_key, workflow: $workflow, trigger: $trigger, count: 1, last: $hash, owner: $owner, in_progress: $in_progress, trial: $trial, index_trigger: $index_trigger, started_by: $started_by, started_at: $started_at, ended_at: $ended_at, summary: $summary, listed: $listed, index_form: $index_form, indexed_count: 1 } RETURN NONE;
CREATE type::record('workflow_entry', [$run, 0]) CONTENT { run: $run, position: 0, owner: $owner, bytes: $bytes, json: $json } RETURN NONE;
FOR $wait IN $waits { UPSERT type::record('workflow_wait', [$run, $wait.key]) CONTENT { run: $run, workflow: $workflow, key: $wait.key, ordinal: $wait.ordinal, json: $wait.json } RETURN NONE; };
FOR $timer IN $timers { CREATE type::record('workflow_timer', [$run, $timer.ordinal]) CONTENT { run: $run, ordinal: $timer.ordinal, due_at: $timer.due_at, json: $timer.json } RETURN NONE; };
COMMIT TRANSACTION;";

/// Appends one entry. The four refusals are checked in the transaction that
/// writes, against the head row every other writer of this run also writes.
///
/// The index is replaced whole: the rows of the state before this entry go and
/// the rows of the state after it are written. A question is one row under its
/// own name, so one asked again under that name is one row, not two.
const APPEND: &str = "BEGIN TRANSACTION;
LET $place = type::record('workflow_run', [$run]);
LET $head = (SELECT count, last, owner, workflow FROM ONLY $place);
IF $head = NONE { THROW 'sovra-workflow/not-found'; };
IF $entry_run != $run { THROW 'sovra-workflow/wrong-run'; };
IF $head.count != $seq OR $head.last != $prev { THROW string::concat('sovra-workflow/conflict/', <string> $head.count); };
IF $head.owner > $owner { THROW 'sovra-workflow/stale-owner'; };
CREATE type::record('workflow_entry', [$run, $seq]) CONTENT { run: $run, position: $seq, owner: $owner, bytes: $bytes, json: $json } RETURN NONE;
UPDATE $place SET count = $seq + 1, last = $hash, owner = $owner, in_progress = $in_progress, trial = $trial, index_trigger = $index_trigger, started_by = $started_by, started_at = $started_at, ended_at = $ended_at, summary = $summary, listed = $listed, run_key = $run_key, index_form = $index_form, indexed_count = $seq + 1 RETURN NONE;
DELETE workflow_wait WHERE run = $run RETURN NONE;
FOR $wait IN $waits { UPSERT type::record('workflow_wait', [$run, $wait.key]) CONTENT { run: $run, workflow: $head.workflow, key: $wait.key, ordinal: $wait.ordinal, json: $wait.json } RETURN NONE; };
DELETE workflow_timer WHERE run = $run RETURN NONE;
FOR $timer IN $timers { CREATE type::record('workflow_timer', [$run, $timer.ordinal]) CONTENT { run: $run, ordinal: $timer.ordinal, due_at: $timer.due_at, json: $timer.json } RETURN NONE; };
COMMIT TRANSACTION;";

/// The head and the entries are read in one transaction, so an append landing
/// between the two reads cannot make a sound journal look cut short.
const LOAD: &str = "BEGIN TRANSACTION;
SELECT count, last FROM ONLY type::record('workflow_run', [$run]);
SELECT position, json FROM workflow_entry WHERE run = $run ORDER BY position;
COMMIT TRANSACTION;";

/// [`LOAD`] from one entry on.
pub(crate) const LOAD_FROM: &str = "BEGIN TRANSACTION;
SELECT count, last FROM ONLY type::record('workflow_run', [$run]);
SELECT position, json FROM workflow_entry WHERE run = $run AND position >= $from ORDER BY position;
COMMIT TRANSACTION;";

/// The questions the index answers. None of them names the journal table, so
/// finding what is waiting, and listing a workflow's runs, never reads an entry.
pub(crate) const RUNS_IN_PROGRESS: &str =
    "SELECT run, workflow FROM workflow_run WHERE in_progress = true;";
/// A trial run is left out: trying a workflow uses up none of its runs.
pub(crate) const RUNS_STARTED_SINCE: &str = "SELECT count() AS total FROM workflow_run WHERE workflow = $workflow AND trial = false AND started_at >= $since GROUP ALL;";
pub(crate) const OPEN_WAITS: &str = "SELECT run, workflow, ordinal, json FROM workflow_wait;";
pub(crate) const DUE_TIMERS: &str =
    "SELECT run, ordinal, due_at, json FROM workflow_timer WHERE due_at <= $now;";

/// The first page of a workflow's runs, the newest first. `run_key` orders
/// runs that started at the same instant: see [`order_key`].
pub(crate) const LIST_RUNS: &str = "SELECT run, in_progress, trial, index_trigger, started_by, started_at, ended_at, summary, run_key FROM workflow_run WHERE workflow = $workflow AND listed = true ORDER BY started_at DESC, run_key DESC LIMIT $limit;";
/// A later page: only the runs that come after the cursor in that order. The
/// bound on the start is implied by what follows it, and is said first so
/// that the read begins at the cursor's instant, not at the newest run.
pub(crate) const LIST_RUNS_AFTER: &str = "SELECT run, in_progress, trial, index_trigger, started_by, started_at, ended_at, summary, run_key FROM workflow_run WHERE workflow = $workflow AND listed = true AND started_at <= $at AND (started_at < $at OR run_key < $key) ORDER BY started_at DESC, run_key DESC LIMIT $limit;";
/// The runs a later page would start with, counted: the same bounds as
/// [`LIST_RUNS_AFTER`].
pub(crate) const COUNT_RUNS_AFTER: &str = "SELECT count() AS total FROM workflow_run WHERE workflow = $workflow AND listed = true AND started_at <= $at AND (started_at < $at OR run_key < $key) GROUP ALL;";
pub(crate) const COUNT_RUNS: &str = "SELECT count() AS total FROM workflow_run WHERE workflow = $workflow AND listed = true GROUP ALL;";

/// Every workflow with a run, and how many runs it has. It reads every run's
/// row, so it is asked when a driver starts and when a workflow was deleted,
/// and not for each run.
const WORKFLOWS_WITH_RUNS: &str =
    "SELECT workflow, count() AS total FROM workflow_run GROUP BY workflow;";
/// The runs of a workflow that are over and that no list shows. There are
/// none unless a run's first entry was damaged.
pub(crate) const ENDED_RUNS_NOT_LISTED: &str = "SELECT run, started_at, run_key FROM workflow_run WHERE workflow = $workflow AND listed = false AND in_progress = false ORDER BY started_at ASC, run_key ASC LIMIT $limit;";
/// The runs of a workflow that are over, the ones that started first at the
/// front: [`LIST_RUNS`] read from its other end.
pub(crate) const ENDED_RUNS: &str = "SELECT run, started_at, run_key FROM workflow_run WHERE workflow = $workflow AND listed = true AND in_progress = false ORDER BY started_at ASC, run_key ASC LIMIT $limit;";

/// Removes everything kept of a run, in one transaction, and leaves the event
/// that started it recorded as used.
///
/// Whether the run is in progress is read from its own row in the transaction
/// that removes it, against the row every writer of this run also writes. So
/// a run is never removed under an entry that is being written, and one that
/// moved on in between is looked at again. A row that does not say plainly
/// that the run is over counts as a run in progress.
const FORGET_RUN: &str = "BEGIN TRANSACTION;
LET $place = type::record('workflow_run', [$run]);
LET $head = (SELECT in_progress FROM ONLY $place);
IF $head != NONE AND $head.in_progress != false AND $unfinished_too != true { THROW 'sovra-workflow/in-progress'; };
DELETE workflow_entry WHERE run = $run RETURN NONE;
DELETE workflow_wait WHERE run = $run RETURN NONE;
DELETE workflow_timer WHERE run = $run RETURN NONE;
DELETE $place RETURN NONE;
COMMIT TRANSACTION;";

/// The form of the index kept on a run's row, written on every row and
/// recorded for the folder once every row has it. A folder that has not
/// recorded this number may hold rows in an earlier form: the first form had
/// no number, and held nothing a list of runs needs; the second did not say
/// who or what started a run. Raise it whenever what a row holds changes, and
/// every older row is worked out again at the next open.
pub(crate) const INDEX_FORM: i64 = 3;

/// How many runs are looked up at a time when rows are brought up to date.
const REINDEX_BATCH: usize = 100;

/// Rows whose index was not written with their last entry in the form this
/// adapter writes: written before the row held the list parts, or by an
/// earlier Sovra since. A row with no form or no count at all is one of them.
const STALE_ROWS: &str = "SELECT run, trigger, started_at FROM workflow_run WHERE index_form != $form OR indexed_count != count LIMIT $limit;";

/// Writes a run's whole index again, as worked out from its journal, without
/// touching the journal. Refused when the journal has moved since it was read.
const REINDEX_WHOLE: &str = "BEGIN TRANSACTION;
LET $place = type::record('workflow_run', [$run]);
LET $head = (SELECT count, last, workflow FROM ONLY $place);
IF $head = NONE { THROW 'sovra-workflow/not-found'; };
IF $head.count != $count OR $head.last != $last { THROW string::concat('sovra-workflow/conflict/', <string> $head.count); };
UPDATE $place SET in_progress = $in_progress, trial = $trial, index_trigger = $index_trigger, started_by = $started_by, started_at = $started_at, ended_at = $ended_at, summary = $summary, listed = $listed, run_key = $run_key, index_form = $index_form, indexed_count = $count RETURN NONE;
DELETE workflow_wait WHERE run = $run RETURN NONE;
FOR $wait IN $waits { UPSERT type::record('workflow_wait', [$run, $wait.key]) CONTENT { run: $run, workflow: $head.workflow, key: $wait.key, ordinal: $wait.ordinal, json: $wait.json } RETURN NONE; };
DELETE workflow_timer WHERE run = $run RETURN NONE;
FOR $timer IN $timers { CREATE type::record('workflow_timer', [$run, $timer.ordinal]) CONTENT { run: $run, ordinal: $timer.ordinal, due_at: $timer.due_at, json: $timer.json } RETURN NONE; };
COMMIT TRANSACTION;";

/// For a run whose journal no longer reads back sound: only the parts a list
/// of runs shows are written. Whether it counts as in progress, its questions
/// and its timers stay as its last sound write left them.
const REINDEX_LISTING: &str = "BEGIN TRANSACTION;
LET $place = type::record('workflow_run', [$run]);
LET $head = (SELECT count, last FROM ONLY $place);
IF $head = NONE { THROW 'sovra-workflow/not-found'; };
IF $head.count != $count OR $head.last != $last { THROW string::concat('sovra-workflow/conflict/', <string> $head.count); };
UPDATE $place SET trial = $trial, index_trigger = $index_trigger, started_by = $started_by, started_at = $started_at, ended_at = $ended_at, summary = $summary, listed = $listed, run_key = $run_key, index_form = $index_form, indexed_count = $count RETURN NONE;
COMMIT TRANSACTION;";

/// Why a transaction refused to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    NotFound,
    WrongRun,
    /// The journal holds this many entries, which is not what the entry expected.
    Conflict {
        found: u64,
    },
    StaleOwner,
    AlreadyUsed,
    /// The run to forget is not over.
    InProgress,
}

impl Refusal {
    /// Reads a refusal out of a thrown error's message, wherever the engine
    /// puts its own words around it.
    fn read(message: &str) -> Option<Self> {
        let (_, said) = message.split_once(REFUSED)?;
        // The count is the only part that varies, and it is digits to the end.
        if let Some(count) = said.strip_prefix("conflict/") {
            let digits: String = count.chars().take_while(char::is_ascii_digit).collect();
            return digits.parse().ok().map(|found| Self::Conflict { found });
        }
        [
            ("not-found", Self::NotFound),
            ("wrong-run", Self::WrongRun),
            ("stale-owner", Self::StaleOwner),
            ("already-used", Self::AlreadyUsed),
            ("in-progress", Self::InProgress),
        ]
        .into_iter()
        .find(|(name, _)| said.starts_with(name))
        .map(|(_, refusal)| refusal)
    }
}

/// One journal entry as it is stored.
#[derive(SurrealValue)]
struct EntryRow {
    position: i64,
    json: String,
}

#[derive(SurrealValue)]
struct HeadRow {
    count: i64,
    last: Option<String>,
}

/// One open question of a run's index, as it is handed to a write.
#[derive(SurrealValue)]
struct NewWait {
    /// [`WaitId::key`](sovra_core::workflows::WaitId::key): one row for each
    /// question, so one asked again under the same name replaces the old row.
    key: String,
    /// Where it stood in the index, so it is handed back in the same order.
    ordinal: i64,
    json: String,
}

/// One moment of a run's index, as it is handed to a write.
#[derive(SurrealValue)]
struct NewTimer {
    ordinal: i64,
    due_at: i64,
    json: String,
}

#[derive(SurrealValue)]
struct WaitRow {
    run: String,
    workflow: String,
    ordinal: i64,
    json: String,
}

#[derive(SurrealValue)]
struct TimerRow {
    run: String,
    ordinal: i64,
    due_at: i64,
    json: String,
}

#[derive(SurrealValue)]
struct RunRow {
    run: String,
    workflow: String,
}

#[derive(SurrealValue)]
struct CountRow {
    total: i64,
}

#[derive(SurrealValue)]
struct WorkflowCountRow {
    workflow: String,
    total: i64,
}

#[derive(SurrealValue)]
struct EndedRow {
    run: String,
    started_at: Option<i64>,
}

#[derive(SurrealValue)]
struct OwnerRow {
    issued: i64,
}

/// What a run's row holds for a list of runs.
#[derive(SurrealValue)]
struct ListedRow {
    run: String,
    in_progress: bool,
    trial: bool,
    index_trigger: Option<String>,
    started_by: Option<String>,
    started_at: Option<i64>,
    ended_at: Option<i64>,
    summary: String,
}

/// A row whose index must be worked out again from its journal.
#[derive(SurrealValue)]
struct StaleRow {
    run: String,
    /// The event the run was started for, as `start_run` was told it.
    trigger: Option<String>,
    /// On a row written before the index held it: when the first entry was
    /// written.
    started_at: Option<i64>,
}

/// What `meta:workflow_schema` records of this folder.
#[derive(SurrealValue)]
struct SchemaMark {
    definitions: Option<String>,
    index_form: Option<i64>,
}

/// A run's index as it is bound to a write: each part as it was given.
#[derive(SurrealValue)]
struct IndexBindings {
    in_progress: bool,
    trial: bool,
    index_trigger: Option<String>,
    /// The `StartedBy` as the text of its JSON: it can hold a person's name
    /// and what they call their phone.
    started_by: Option<String>,
    started_at: Option<i64>,
    ended_at: Option<i64>,
    /// The `RunSummary` as the text of its JSON, like everything else that
    /// may hold words a person wrote.
    summary: String,
    /// Whether the core lists a run with this index (`RunListing::of`).
    listed: bool,
    /// [`INDEX_FORM`]: the form these parts are written in.
    index_form: i64,
    waits: Vec<NewWait>,
    timers: Vec<NewTimer>,
}

/// Everything one write binds. `start_run` and `append` share it.
#[derive(SurrealValue)]
struct WriteBindings {
    run: String,
    run_key: String,
    /// The run the entry itself names, compared with `run` in the transaction.
    entry_run: String,
    workflow: String,
    trigger: String,
    seq: i64,
    prev: Option<String>,
    owner: i64,
    hash: String,
    bytes: i64,
    json: String,
    #[surreal(flatten)]
    index: IndexBindings,
}

/// What a later page of a list of runs binds.
#[derive(SurrealValue)]
struct AfterBindings {
    workflow: String,
    limit: i64,
    /// The cursor: when its run started, and that run's [`order_key`].
    at: i64,
    key: String,
}

/// Everything one rewrite of a run's index binds.
#[derive(SurrealValue)]
struct ReindexBindings {
    run: String,
    run_key: String,
    /// The head the journal had when it was read.
    count: i64,
    last: Option<String>,
    #[surreal(flatten)]
    index: IndexBindings,
}

/// An entry ready to be written: its text, and the hash of what that text reads
/// back as.
struct Sealed {
    json: String,
    hash: ContentHash,
}

/// A run's rows as they were read: the head exactly as the row holds it, and
/// each entry still as its text.
struct ReadRows {
    count: i64,
    last: Option<String>,
    entries: Vec<EntryRow>,
}

impl ReadRows {
    /// The entry the run started with, when that one can be read, whatever
    /// became of the rest.
    fn first_entry(&self) -> Option<JournalEntry> {
        self.entries
            .first()
            .filter(|row| row.position == 0)
            .and_then(|row| serde_json::from_str(&row.json).ok())
    }

    /// The journal these rows hold. Refused when an entry's text is no
    /// longer an entry, or the head's hash is no longer a hash.
    fn journal(self) -> Result<StoredJournal, WorkflowError> {
        let mut entries = Vec::with_capacity(self.entries.len());
        for row in self.entries {
            // The parse error is not passed on: it can quote the entry.
            let entry: JournalEntry = serde_json::from_str(&row.json).map_err(|_| {
                WorkflowError::Backend(format!(
                    "entry {} of this run is stored as {} bytes that cannot be read",
                    row.position,
                    row.json.len()
                ))
            })?;
            entries.push(entry);
        }
        let last = self
            .last
            .as_deref()
            .map(ContentHash::from_hex)
            .transpose()
            .map_err(|_| {
                WorkflowError::Backend(
                    "the stored hash of this run's last entry is not a hash".to_owned(),
                )
            })?;
        Ok(StoredJournal {
            entries,
            head: JournalHead {
                count: read_back(self.count, "entry count")?,
                last,
            },
        })
    }
}

fn unavailable(what: &str) -> WorkflowError {
    WorkflowError::Unavailable(what.to_owned())
}

/// A failure of the database, with what was being done. The database's words
/// are cut short: see [`ERROR_TEXT_BYTES`].
fn failed(doing: &str, error: &dyn std::fmt::Display) -> WorkflowError {
    let mut text = error.to_string();
    if text.len() > ERROR_TEXT_BYTES {
        let mut end = ERROR_TEXT_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push('…');
    }
    WorkflowError::Backend(format!("{doing}: {text}"))
}

/// A number as the database keeps it. Its whole numbers are signed, so the
/// upper half of `u64` is refused. No run reaches it: that many entries or
/// take-overs would take longer than the computer lasts.
fn stored(number: u64, what: &str) -> Result<i64, WorkflowError> {
    i64::try_from(number)
        .map_err(|_| WorkflowError::Backend(format!("{what} {number} is too large to store")))
}

fn read_back(number: i64, what: &str) -> Result<u64, WorkflowError> {
    u64::try_from(number)
        .map_err(|_| WorkflowError::Backend(format!("the stored {what} is negative: {number}")))
}

fn named(name: &str, what: &str) -> Result<String, WorkflowError> {
    if name.len() > MAX_NAME_BYTES {
        return Err(WorkflowError::Backend(format!(
            "the name of this {what} is {} bytes long, and the most kept is {MAX_NAME_BYTES}",
            name.len()
        )));
    }
    Ok(name.to_owned())
}

/// The entry as the text it is stored as. Refused when it is too large, and
/// when reading that text back does not give an entry with the same hash.
fn seal(entry: &JournalEntry) -> Result<Sealed, WorkflowError> {
    let json = serde_json::to_string(entry)
        .map_err(|_| WorkflowError::Backend("this entry cannot be written as text".to_owned()))?;
    if json.len() > MAX_ENTRY_BYTES {
        return Err(WorkflowError::Backend(format!(
            "entry {} of this run is {} bytes, and the most kept is {MAX_ENTRY_BYTES}",
            entry.seq,
            json.len()
        )));
    }
    let hash = entry.hash();
    // The parse error is not passed on: it can quote what it was reading.
    let same = serde_json::from_str::<JournalEntry>(&json).is_ok_and(|back| back.hash() == hash);
    if !same {
        return Err(WorkflowError::Backend(format!(
            "entry {} of this run would not read back as it was written",
            entry.seq
        )));
    }
    Ok(Sealed { json, hash })
}

/// What a run's row is ordered by among runs that started at the same instant:
/// the bytes of its name in hex.
///
/// The port orders names as text, byte by byte. How the database orders text
/// is the database's business: it could fold case, follow a language's rules,
/// or count letters outside the first plane as two. Hex is sixteen plain
/// letters, two for every byte and in the order of the bytes, so comparing two
/// of these keys letter by letter is comparing the names byte by byte, and the
/// only thing asked of the database is that `0` to `9` come before `a` to `f`.
///
/// The pinned engine (3.3.5) does order names themselves byte by byte: that
/// was checked once for every Unicode character, by value and through an
/// index. The key is kept so that the list does not rest on it staying so.
pub(crate) fn order_key(run: &str) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut key = String::with_capacity(run.len() * 2);
    for byte in run.bytes() {
        key.push(char::from(DIGITS[usize::from(byte >> 4)]));
        key.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    key
}

/// The index as it is bound to a write. It is written exactly as given: the
/// adapter adds only where each question and timer stood, so it can hand them
/// back in the same order, and whether the core lists a run with this index.
fn index_bindings(run: &RunId, index: &RunIndex) -> Result<IndexBindings, WorkflowError> {
    fn unwritable<E>(_: E) -> WorkflowError {
        WorkflowError::Backend("this run's index cannot be written".to_owned())
    }
    let summary = serde_json::to_string(&index.summary).map_err(unwritable)?;
    let started_by = index
        .started_by
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(unwritable)?;
    let mut bytes = summary.len() + started_by.as_ref().map_or(0, String::len);
    let mut waits = Vec::with_capacity(index.waits.len());
    for (ordinal, wait) in index.waits.iter().enumerate() {
        let json = serde_json::to_string(wait).map_err(unwritable)?;
        bytes = bytes.saturating_add(json.len());
        waits.push(NewWait {
            key: named(&wait.wait.key(), "question")?,
            ordinal: i64::try_from(ordinal).map_err(unwritable)?,
            json,
        });
    }
    let mut timers = Vec::with_capacity(index.timers.len());
    for (ordinal, (timer, due_at)) in index.timers.iter().enumerate() {
        let json = serde_json::to_string(timer).map_err(unwritable)?;
        bytes = bytes.saturating_add(json.len());
        timers.push(NewTimer {
            ordinal: i64::try_from(ordinal).map_err(unwritable)?,
            due_at: due_at.0,
            json,
        });
    }
    if bytes > MAX_INDEX_BYTES {
        return Err(WorkflowError::Backend(format!(
            "this run's index is {bytes} bytes, and the most kept is {MAX_INDEX_BYTES}"
        )));
    }
    let index_trigger = index
        .trigger
        .as_ref()
        .map(|trigger| named(trigger.as_str(), "event"))
        .transpose()?;
    Ok(IndexBindings {
        in_progress: index.in_progress,
        trial: index.trial,
        index_trigger,
        started_by,
        started_at: index.started_at.map(|at| at.0),
        ended_at: index.ended_at.map(|at| at.0),
        summary,
        // The core's own rule for what is a run to list, asked once here so
        // that a list and a count are one query on an index.
        listed: RunListing::of(run, index).is_some(),
        index_form: INDEX_FORM,
        waits,
        timers,
    })
}

/// How many workflows are looked up in one request for their latest runs.
const LATEST_AT_ONCE: usize = 50;

/// [`LIST_RUNS`] for the newest run of the workflow bound as `workflow_`
/// and `place`.
pub(crate) fn latest_run(place: usize) -> String {
    let statement = LIST_RUNS
        .replace("$workflow", &format!("$workflow_{place}"))
        .replace("$limit", "1");
    format!("{statement}\n")
}

/// A row of the list of runs, as the core reads it: `None` for a run the core
/// does not list.
fn listing(row: ListedRow) -> Result<Option<RunListing>, WorkflowError> {
    // The parse error is not passed on: it can quote the summary, which may
    // hold words a person wrote into a workflow.
    let summary: RunSummary = serde_json::from_str(&row.summary).map_err(|_| {
        WorkflowError::Backend(format!(
            "what the list says of run {} is stored as {} bytes that cannot be read",
            row.run,
            row.summary.len()
        ))
    })?;
    let started_by = row
        .started_by
        .map(|text| serde_json::from_str::<StartedBy>(&text))
        .transpose()
        .map_err(|_| {
            WorkflowError::Backend(format!(
                "what started run {} is stored in a form that cannot be read",
                row.run
            ))
        })?;
    let run = RunId::new(row.run);
    // The row as the index it was written from, and the core's own rule for
    // what a list shows of it.
    let index = RunIndex {
        in_progress: row.in_progress,
        waits: Vec::new(),
        timers: Vec::new(),
        trial: row.trial,
        trigger: row.index_trigger.map(TriggerEventId::new),
        started_by,
        started_at: row.started_at.map(Timestamp),
        ended_at: row.ended_at.map(Timestamp),
        summary,
    };
    Ok(RunListing::of(&run, &index))
}

impl SurrealStore {
    /// Defines the workflow tables when this folder does not have them yet, or
    /// has an earlier definition of them. Called from `open`, after the tables
    /// every store carries.
    ///
    /// It then brings every run's row up to date, when this folder has not
    /// recorded that its rows are: see [`Self::bring_run_indexes_up_to_date`].
    pub(crate) async fn apply_workflow_schema(&self) -> Result<(), MemoryError> {
        let wanted = schema::fingerprint(&[WORKFLOW_SCHEMA]);
        let recorded: Option<SchemaMark> = self
            .query(
                "SELECT definitions, index_form FROM ONLY meta:workflow_schema;",
                surrealdb::types::Object::default(),
            )
            .await?
            .take(0)
            .map_err(|error| backend(&error))?;
        let defined = recorded
            .as_ref()
            .is_some_and(|mark| mark.definitions.as_deref() == Some(wanted.as_str()));
        let rows_current = recorded
            .as_ref()
            .is_some_and(|mark| mark.index_form == Some(INDEX_FORM));
        if defined && rows_current {
            return Ok(());
        }
        if !defined {
            // Another fingerprint means another Sovra opened this folder last,
            // and it may have written rows in its own form. The record that
            // the rows are current is withdrawn with the definitions, in one
            // transaction, so a crash from here on is finished at the next
            // open whichever statement it lands on.
            self.query(
                &format!(
                    "BEGIN TRANSACTION;\n{WORKFLOW_SCHEMA}\nUPSERT meta:workflow_schema SET definitions = $definitions, index_form = NONE;\nCOMMIT TRANSACTION;"
                ),
                ("definitions", wanted),
            )
            .await?;
        }
        self.bring_run_indexes_up_to_date()
            .await
            .map_err(|error| MemoryError::Backend(error.to_string()))?;
        self.query(
            "UPSERT meta:workflow_schema SET index_form = $form;",
            ("form", INDEX_FORM),
        )
        .await?;
        Ok(())
    }

    /// Works out again, from its journal, the index of every run whose row
    /// was not written with its last entry by this adapter: a row from before
    /// the index held what a list of runs needs, or one an earlier Sovra has
    /// written to since.
    ///
    /// The adapter decides nothing here either. It reads the journal back and
    /// stores what the core's own `RunIndex::of` gives for it, exactly as a
    /// driver would have handed it over with the run's last entry.
    ///
    /// One run is one transaction, and a row is marked in the transaction that
    /// brings it up to date. A crash part of the way leaves the rest unmarked,
    /// and the next open carries on with those. Runs are looked up a hundred
    /// at a time and one journal is held at once, so a folder of any size is
    /// done in bounded memory.
    async fn bring_run_indexes_up_to_date(&self) -> Result<(), WorkflowError> {
        const DOING: &str = "bringing the list of runs up to date";
        let mut whole = 0_u64;
        let mut unsound = 0_u64;
        loop {
            let mut response = self
                .workflow_query(
                    DOING,
                    STALE_ROWS,
                    (
                        "limit",
                        i64::try_from(REINDEX_BATCH).unwrap_or(i64::MAX),
                        "form",
                        INDEX_FORM,
                    ),
                )
                .await?
                .map_err(|refusal| unexpected(DOING, refusal))?;
            let rows: Vec<StaleRow> = response.take(0).map_err(|error| failed(DOING, &error))?;
            if rows.is_empty() {
                break;
            }
            for row in rows {
                if self.reindex_run(DOING, row).await? {
                    whole += 1;
                } else {
                    unsound += 1;
                }
            }
        }
        if whole + unsound > 0 {
            tracing::info!(
                runs = whole + unsound,
                unsound,
                "workflow run rows brought up to date from their journals"
            );
        }
        Ok(())
    }

    /// Brings one row up to date. `true` when its journal read back sound and
    /// the whole index was written again.
    async fn reindex_run(&self, doing: &str, row: StaleRow) -> Result<bool, WorkflowError> {
        /// A journal cannot move while a folder is being opened. Should one
        /// ever, it is read again rather than written over.
        const TRIES: u32 = 4;
        let run = RunId::new(row.run);
        for _ in 0..TRIES {
            let Some(rows) = self.read_rows(doing, &run).await? else {
                // The row was there a moment ago, and no run is forgotten
                // while the folder is being opened.
                return Err(WorkflowError::NotFound(run.to_string()));
            };
            let count = rows.count;
            let last = rows.last.clone();
            let first = rows.first_entry();
            // Sound means what it means to a driver: every entry reads, and
            // the core's own `load` takes the journal with its head.
            let state = rows.journal().ok().map(|journal| {
                let state = journal.state();
                (journal, state)
            });
            let (index, sound) = match state {
                Some((_, Ok(state))) => (RunIndex::of(&state), true),
                unsound => {
                    // Nothing may be carried on from this journal, and the
                    // list says so in the core's own word for it. What its
                    // entries still show of how the run started is kept, and
                    // failing that what the row has held since the run began.
                    let entries = unsound.map_or_else(
                        || first.into_iter().collect(),
                        |(journal, _)| journal.entries,
                    );
                    let mut index = RunIndex::of(&fold(&entries));
                    index.summary = RunSummary::Damaged;
                    index.trigger = index
                        .trigger
                        .or_else(|| row.trigger.clone().map(TriggerEventId::new));
                    index.started_at = index.started_at.or(row.started_at.map(Timestamp));
                    (index, false)
                }
            };
            let bindings = ReindexBindings {
                run_key: order_key(run.as_str()),
                count,
                last,
                index: index_bindings(&run, &index)?,
                run: run.as_str().to_owned(),
            };
            let statements = if sound {
                REINDEX_WHOLE
            } else {
                REINDEX_LISTING
            };
            match self.workflow_query(doing, statements, bindings).await? {
                Ok(_) => {
                    tracing::debug!(
                        %run,
                        entries = count,
                        sound,
                        "workflow run row brought up to date"
                    );
                    return Ok(sound);
                }
                Err(Refusal::Conflict { .. }) => {}
                Err(refusal) => return Err(unexpected(doing, refusal)),
            }
        }
        Err(unavailable(&format!(
            "{doing}: a run kept changing while it was read"
        )))
    }

    /// A run's head and its entries as they are stored, read in one
    /// transaction. `None` when there is no such run.
    async fn read_rows(&self, doing: &str, run: &RunId) -> Result<Option<ReadRows>, WorkflowError> {
        let response = self
            .workflow_query(doing, LOAD, ("run", named(run.as_str(), "run")?))
            .await?
            .map_err(|refusal| unexpected(doing, refusal))?;
        Self::rows_of(doing, response)
    }

    /// The head and the entries, out of the answer to [`LOAD`] or
    /// [`LOAD_FROM`].
    fn rows_of(
        doing: &str,
        mut response: IndexedResults,
    ) -> Result<Option<ReadRows>, WorkflowError> {
        // `BEGIN` has a place of its own among the results, so the two reads
        // are the second and the third.
        let head: Option<HeadRow> = response.take(1).map_err(|error| failed(doing, &error))?;
        let Some(head) = head else {
            return Ok(None);
        };
        let mut entries: Vec<EntryRow> = response.take(2).map_err(|error| failed(doing, &error))?;
        // The order is part of what is handed back, so it does not rest on the
        // database's own ordering of a query.
        entries.sort_by_key(|row| row.position);
        Ok(Some(ReadRows {
            count: head.count,
            last: head.last,
            entries,
        }))
    }

    /// Runs statements for the workflow port. A transaction that lost to
    /// another writer wrote nothing, so it is run again. A refusal thrown by
    /// the statements comes back as `Ok(Err(..))`; it is an answer, not a fault.
    async fn workflow_query(
        &self,
        doing: &str,
        statements: &str,
        bindings: impl IntoVariables,
    ) -> Result<Result<IndexedResults, Refusal>, WorkflowError> {
        // With local encryption the database is in memory, and stays readable
        // there for a moment after Sovra was locked.
        self.ensure_unlocked()
            .map_err(|error| not_kept(doing, &error))?;
        let bindings = surrealdb::types::Object::from(
            bindings
                .into_variables()
                .map_err(|error| failed(doing, &error))?,
        );
        for _ in 0..CONFLICT_TRIES {
            let mut response = match self.db.query(statements).bind(bindings.clone()).await {
                Err(error) if transaction_conflict(&error) => continue,
                Err(error) if error.is_connection() => {
                    return Err(unavailable(&format!("{doing}: the database is closed")));
                }
                Err(error) => return Err(failed(doing, &error)),
                Ok(response) => response,
            };
            let errors = response.take_errors();
            if errors.is_empty() {
                return Ok(Ok(response));
            }
            let thrown = errors
                .values()
                .filter(|error| error.is_thrown())
                .find_map(|error| Refusal::read(error.message()));
            if let Some(refusal) = thrown {
                return Ok(Err(refusal));
            }
            if errors.values().any(transaction_conflict) {
                continue;
            }
            // A rolled-back transaction also reports its other statements as
            // not run. The one that was run and failed is the cause.
            let cause = errors.iter().min_by_key(|(index, error)| {
                (
                    matches!(
                        error.query_details(),
                        Some(
                            surrealdb::types::QueryError::NotExecuted
                                | surrealdb::types::QueryError::Cancelled
                        )
                    ),
                    **index,
                )
            });
            return Err(match cause {
                Some((_, error)) => failed(doing, error),
                None => failed(doing, &"the database refused the write"),
            });
        }
        Err(unavailable(&format!(
            "{doing}: other writers kept getting in first"
        )))
    }

    /// Runs statements that change something, and returns once the change is on
    /// the disk. A plain database syncs every commit. An encrypted one is in
    /// memory, so it is written down before anyone may rely on the change: a
    /// step is carried out only after the entry that announces it is kept.
    async fn workflow_change(
        &self,
        doing: &str,
        statements: &str,
        bindings: impl IntoVariables,
    ) -> Result<Result<IndexedResults, Refusal>, WorkflowError> {
        self.change_and_keep(self.workflow_query(doing, statements, bindings), |error| {
            not_kept(doing, error)
        })
        .await
    }

    /// Returns once what was just read is on the disk: see
    /// [`Self::nothing_unkept`].
    async fn only_what_is_kept(&self, doing: &str) -> Result<(), WorkflowError> {
        self.nothing_unkept()
            .await
            .map_err(|error| not_kept(doing, &error))
    }

    /// One write of the port: the entry, the head and the index together.
    #[expect(
        clippy::too_many_arguments,
        reason = "one private call site per port method; a struct would only rename the arguments"
    )]
    async fn write_entry(
        &self,
        doing: &str,
        statements: &str,
        run: &RunId,
        workflow: &str,
        trigger: &str,
        entry: &JournalEntry,
        index: &RunIndex,
    ) -> Result<Result<Sealed, Refusal>, WorkflowError> {
        let sealed = seal(entry)?;
        let bindings = WriteBindings {
            run: named(run.as_str(), "run")?,
            run_key: order_key(run.as_str()),
            entry_run: named(entry.run.as_str(), "run")?,
            workflow: workflow.to_owned(),
            trigger: trigger.to_owned(),
            seq: stored(entry.seq, "the entry number")?,
            prev: entry.prev.map(|prev| prev.to_hex()),
            owner: stored(entry.owner, "the owner number")?,
            hash: sealed.hash.to_hex(),
            bytes: i64::try_from(sealed.json.len()).unwrap_or(i64::MAX),
            json: sealed.json.clone(),
            index: index_bindings(run, index)?,
        };
        Ok(self
            .workflow_change(doing, statements, bindings)
            .await?
            .map(|_| sealed))
    }
}

/// What a database that could not be reached or written down means to a run.
fn not_kept(doing: &str, error: &MemoryError) -> WorkflowError {
    match error {
        MemoryError::Unavailable(why) => unavailable(&format!("{doing}: {why}")),
        MemoryError::InvalidInput(_)
        | MemoryError::Backend(_)
        | MemoryError::NotFound(_)
        | MemoryError::EmbeddingMismatch { .. } => failed(doing, error),
    }
}

/// A refusal that this statement can never throw. It would mean the statements
/// and the code that reads them no longer agree.
fn unexpected(doing: &str, refusal: Refusal) -> WorkflowError {
    WorkflowError::Backend(format!("{doing}: the database answered {refusal:?}"))
}

#[async_trait]
impl WorkflowStore for SurrealStore {
    async fn next_owner(&self) -> Result<u64, WorkflowError> {
        const DOING: &str = "taking an owner number";
        // One statement is one transaction: two callers at once collide on the
        // row, and the loser is run again on the number the winner left.
        let mut response = self
            .workflow_change(
                DOING,
                "UPSERT workflow_counter:owner SET issued = (issued ?? 0) + 1 RETURN issued;",
                surrealdb::types::Object::default(),
            )
            .await?
            .map_err(|refusal| unexpected(DOING, refusal))?;
        let rows: Vec<OwnerRow> = response.take(0).map_err(|error| failed(DOING, &error))?;
        let issued = rows
            .first()
            .ok_or_else(|| failed(DOING, &"the counter gave no number"))?
            .issued;
        tracing::debug!(owner = issued, "workflow owner number issued");
        read_back(issued, "owner number")
    }

    async fn start_run(
        &self,
        workflow: &WorkflowId,
        trigger: &TriggerEventId,
        run: &RunId,
        first: JournalEntry,
        index: RunIndex,
    ) -> Result<StartClaim, WorkflowError> {
        const DOING: &str = "starting a run";
        let workflow_name = named(workflow.as_str(), "workflow")?;
        let trigger_name = named(trigger.as_str(), "event")?;
        let written = self
            .write_entry(
                DOING,
                START_RUN,
                run,
                &workflow_name,
                &trigger_name,
                &first,
                &index,
            )
            .await?;
        match written {
            Ok(sealed) => {
                tracing::debug!(
                    %run,
                    %workflow,
                    owner = first.owner,
                    bytes = sealed.json.len(),
                    "workflow run started"
                );
                Ok(StartClaim::Started)
            }
            Err(Refusal::AlreadyUsed) => {
                // A claim is never changed or removed, so reading it after the
                // refused transaction gives the run that transaction saw.
                let mut response = self
                    .workflow_query(
                        DOING,
                        "SELECT VALUE run FROM ONLY type::record('workflow_trigger', [$workflow, $trigger]);",
                        ("workflow", workflow_name, "trigger", trigger_name),
                    )
                    .await?
                    .map_err(|refusal| unexpected(DOING, refusal))?;
                let earlier: Option<String> =
                    response.take(0).map_err(|error| failed(DOING, &error))?;
                let earlier = earlier
                    .ok_or_else(|| failed(DOING, &"the run this event started is not recorded"))?;
                self.only_what_is_kept(DOING).await?;
                tracing::debug!(%run, %workflow, earlier = %earlier, "workflow event already used");
                Ok(StartClaim::AlreadyUsed {
                    run: RunId::new(earlier),
                })
            }
            Err(Refusal::WrongRun) => Err(WorkflowError::WrongRun),
            Err(Refusal::Conflict { found }) => Err(WorkflowError::Conflict {
                expected: first.seq,
                found,
            }),
            Err(refusal @ (Refusal::NotFound | Refusal::StaleOwner | Refusal::InProgress)) => {
                Err(unexpected(DOING, refusal))
            }
        }
    }

    async fn append(
        &self,
        run: &RunId,
        entry: JournalEntry,
        index: RunIndex,
    ) -> Result<(), WorkflowError> {
        const DOING: &str = "writing an entry";
        // The workflow and the event belong to the run's first entry. An
        // append names neither: the statements take the workflow of an open
        // question from the run's own row.
        let written = self
            .write_entry(DOING, APPEND, run, "", "", &entry, &index)
            .await?;
        match written {
            Ok(sealed) => {
                tracing::debug!(
                    %run,
                    seq = entry.seq,
                    owner = entry.owner,
                    bytes = sealed.json.len(),
                    "workflow entry appended"
                );
                Ok(())
            }
            Err(Refusal::NotFound) => Err(WorkflowError::NotFound(run.to_string())),
            Err(Refusal::WrongRun) => Err(WorkflowError::WrongRun),
            Err(Refusal::Conflict { found }) => Err(WorkflowError::Conflict {
                expected: entry.seq,
                found,
            }),
            Err(Refusal::StaleOwner) => Err(WorkflowError::StaleOwner),
            Err(refusal @ (Refusal::AlreadyUsed | Refusal::InProgress)) => {
                Err(unexpected(DOING, refusal))
            }
        }
    }

    async fn load(&self, run: &RunId) -> Result<StoredJournal, WorkflowError> {
        const DOING: &str = "reading a run";
        let rows = self.read_rows(DOING, run).await?;
        self.only_what_is_kept(DOING).await?;
        rows.ok_or_else(|| WorkflowError::NotFound(run.to_string()))?
            .journal()
    }

    async fn load_from(&self, run: &RunId, from: u64) -> Result<StoredJournal, WorkflowError> {
        const DOING: &str = "reading the end of a run";
        let response = self
            .workflow_query(
                DOING,
                LOAD_FROM,
                (
                    "run",
                    named(run.as_str(), "run")?,
                    "from",
                    stored(from, "the entry number")?,
                ),
            )
            .await?
            .map_err(|refusal| unexpected(DOING, refusal))?;
        let rows = Self::rows_of(DOING, response)?;
        self.only_what_is_kept(DOING).await?;
        rows.ok_or_else(|| WorkflowError::NotFound(run.to_string()))?
            .journal()
    }

    async fn runs_in_progress(&self) -> Result<Vec<(RunId, WorkflowId)>, WorkflowError> {
        const DOING: &str = "listing runs in progress";
        let mut response = self
            .workflow_query(DOING, RUNS_IN_PROGRESS, surrealdb::types::Object::default())
            .await?
            .map_err(|refusal| unexpected(DOING, refusal))?;
        let rows: Vec<RunRow> = response.take(0).map_err(|error| failed(DOING, &error))?;
        let mut runs: Vec<(RunId, WorkflowId)> = rows
            .into_iter()
            .map(|row| (RunId::new(row.run), WorkflowId::new(row.workflow)))
            .collect();
        runs.sort();
        Ok(runs)
    }

    async fn runs_started_since(
        &self,
        workflow: &WorkflowId,
        since: Timestamp,
    ) -> Result<u32, WorkflowError> {
        const DOING: &str = "counting runs";
        let mut response = self
            .workflow_query(
                DOING,
                RUNS_STARTED_SINCE,
                (
                    "workflow",
                    named(workflow.as_str(), "workflow")?,
                    "since",
                    since.0,
                ),
            )
            .await?
            .map_err(|refusal| unexpected(DOING, refusal))?;
        let rows: Vec<CountRow> = response.take(0).map_err(|error| failed(DOING, &error))?;
        let total = rows.first().map_or(0, |row| row.total);
        // More runs than fit are still "too many" to whoever is counting.
        Ok(u32::try_from(total.max(0)).unwrap_or(u32::MAX))
    }

    async fn list_runs(
        &self,
        workflow: &WorkflowId,
        limit: usize,
        before: Option<&RunCursor>,
    ) -> Result<Vec<RunListing>, WorkflowError> {
        const DOING: &str = "listing a workflow's runs";
        let workflow_name = named(workflow.as_str(), "workflow")?;
        let limit = limit.min(MAX_RUNS_LISTED);
        if limit == 0 {
            return Ok(Vec::new());
        }
        let most = i64::try_from(limit).unwrap_or(i64::MAX);
        let found = match before {
            None => {
                self.workflow_query(DOING, LIST_RUNS, ("workflow", workflow_name, "limit", most))
                    .await?
            }
            // A cursor is a place in the order, whether or not a run stands
            // there: its name is turned into a key like any run's.
            Some(cursor) => {
                self.workflow_query(
                    DOING,
                    LIST_RUNS_AFTER,
                    AfterBindings {
                        workflow: workflow_name,
                        limit: most,
                        at: cursor.started_at.0,
                        key: order_key(cursor.run.as_str()),
                    },
                )
                .await?
            }
        };
        let mut response = found.map_err(|refusal| unexpected(DOING, refusal))?;
        let rows: Vec<ListedRow> = response.take(0).map_err(|error| failed(DOING, &error))?;
        let mut runs = Vec::with_capacity(rows.len());
        for row in rows {
            runs.extend(listing(row)?);
        }
        // The database chose and ordered the page. The core's rule is put to
        // it once more, so what is handed back is in the core's order by the
        // core's own comparison.
        Ok(RunListing::page(runs, limit, before))
    }

    async fn count_runs(&self, workflow: &WorkflowId) -> Result<u64, WorkflowError> {
        const DOING: &str = "counting a workflow's runs";
        let mut response = self
            .workflow_query(
                DOING,
                COUNT_RUNS,
                ("workflow", named(workflow.as_str(), "workflow")?),
            )
            .await?
            .map_err(|refusal| unexpected(DOING, refusal))?;
        let rows: Vec<CountRow> = response.take(0).map_err(|error| failed(DOING, &error))?;
        read_back(rows.first().map_or(0, |row| row.total), "count of runs")
    }

    async fn count_runs_after(
        &self,
        workflow: &WorkflowId,
        after: &RunCursor,
    ) -> Result<u64, WorkflowError> {
        const DOING: &str = "counting a workflow's older runs";
        let mut response = self
            .workflow_query(
                DOING,
                COUNT_RUNS_AFTER,
                (
                    "workflow",
                    named(workflow.as_str(), "workflow")?,
                    "at",
                    after.started_at.0,
                    "key",
                    order_key(after.run.as_str()),
                ),
            )
            .await?
            .map_err(|refusal| unexpected(DOING, refusal))?;
        let rows: Vec<CountRow> = response.take(0).map_err(|error| failed(DOING, &error))?;
        read_back(rows.first().map_or(0, |row| row.total), "count of runs")
    }

    async fn latest_runs(
        &self,
        workflows: &[WorkflowId],
    ) -> Result<Vec<(WorkflowId, RunListing)>, WorkflowError> {
        const DOING: &str = "finding each workflow's latest run";
        let mut latest = Vec::with_capacity(workflows.len());
        for some in workflows.chunks(LATEST_AT_ONCE) {
            // One small read for each, on the index a list of runs is read
            // from, all sent together.
            let statements: String = (0..some.len()).map(latest_run).collect();
            let mut names = surrealdb::types::Object::default();
            for (place, workflow) in some.iter().enumerate() {
                names.insert(
                    format!("workflow_{place}"),
                    named(workflow.as_str(), "workflow")?,
                );
            }
            let mut response = self
                .workflow_query(DOING, &statements, names)
                .await?
                .map_err(|refusal| unexpected(DOING, refusal))?;
            for (place, workflow) in some.iter().enumerate() {
                let rows: Vec<ListedRow> = response
                    .take(place)
                    .map_err(|error| failed(DOING, &error))?;
                for row in rows {
                    latest.extend(listing(row)?.map(|run| (workflow.clone(), run)));
                }
            }
        }
        Ok(latest)
    }

    async fn workflows_with_runs(&self) -> Result<Vec<(WorkflowId, u64)>, WorkflowError> {
        const DOING: &str = "counting every workflow's runs";
        let mut response = self
            .workflow_query(
                DOING,
                WORKFLOWS_WITH_RUNS,
                surrealdb::types::Object::default(),
            )
            .await?
            .map_err(|refusal| unexpected(DOING, refusal))?;
        let rows: Vec<WorkflowCountRow> =
            response.take(0).map_err(|error| failed(DOING, &error))?;
        let mut counted = rows
            .into_iter()
            .map(|row| {
                Ok((
                    WorkflowId::new(row.workflow),
                    read_back(row.total, "count of runs")?,
                ))
            })
            .collect::<Result<Vec<_>, WorkflowError>>()?;
        counted.sort();
        Ok(counted)
    }

    async fn ended_runs(
        &self,
        workflow: &WorkflowId,
        limit: usize,
    ) -> Result<Vec<EndedRun>, WorkflowError> {
        const DOING: &str = "finding a workflow's first runs";
        let limit = limit.min(MAX_RUNS_LISTED);
        if limit == 0 {
            return Ok(Vec::new());
        }
        // Each statement is read through the index the list is read from. The
        // order the two make together is put to the core's rule below.
        let mut response = self
            .workflow_query(
                DOING,
                &format!("{ENDED_RUNS_NOT_LISTED}\n{ENDED_RUNS}"),
                (
                    "workflow",
                    named(workflow.as_str(), "workflow")?,
                    "limit",
                    i64::try_from(limit).unwrap_or(i64::MAX),
                ),
            )
            .await?
            .map_err(|refusal| unexpected(DOING, refusal))?;
        let mut rows: Vec<EndedRow> = response.take(0).map_err(|error| failed(DOING, &error))?;
        let listed: Vec<EndedRow> = response.take(1).map_err(|error| failed(DOING, &error))?;
        rows.extend(listed);
        let ended = rows
            .into_iter()
            .map(|row| EndedRun {
                run: RunId::new(row.run),
                started_at: row.started_at.map(Timestamp),
            })
            .collect();
        Ok(EndedRun::first(ended, limit))
    }

    async fn forget_run(&self, run: &RunId, which: Forget) -> Result<Forgotten, WorkflowError> {
        const DOING: &str = "removing a run";
        let unfinished_too = match which {
            Forget::OnlyEnded => false,
            Forget::EvenUnfinished => true,
        };
        let removed = self
            .workflow_change(
                DOING,
                FORGET_RUN,
                (
                    "run",
                    named(run.as_str(), "run")?,
                    "unfinished_too",
                    unfinished_too,
                ),
            )
            .await?;
        match removed {
            Ok(_) => {
                tracing::debug!(%run, "workflow run removed");
                Ok(Forgotten::Gone)
            }
            Err(Refusal::InProgress) => Ok(Forgotten::InProgress),
            Err(
                refusal @ (Refusal::NotFound
                | Refusal::WrongRun
                | Refusal::Conflict { .. }
                | Refusal::StaleOwner
                | Refusal::AlreadyUsed),
            ) => Err(unexpected(DOING, refusal)),
        }
    }

    async fn open_waits(&self) -> Result<Vec<OpenWait>, WorkflowError> {
        const DOING: &str = "listing open questions";
        let mut response = self
            .workflow_query(DOING, OPEN_WAITS, surrealdb::types::Object::default())
            .await?
            .map_err(|refusal| unexpected(DOING, refusal))?;
        let mut rows: Vec<WaitRow> = response.take(0).map_err(|error| failed(DOING, &error))?;
        rows.sort_by(|a, b| (&a.run, a.ordinal).cmp(&(&b.run, b.ordinal)));
        rows.into_iter()
            .map(|row| {
                let wait: WaitOpened = serde_json::from_str(&row.json).map_err(|_| {
                    WorkflowError::Backend(format!(
                        "an open question of run {} is stored as {} bytes that cannot be read",
                        row.run,
                        row.json.len()
                    ))
                })?;
                Ok(OpenWait {
                    run: RunId::new(row.run),
                    workflow: WorkflowId::new(row.workflow),
                    wait,
                })
            })
            .collect()
    }

    async fn due_timers(&self, now: Timestamp) -> Result<Vec<DueTimer>, WorkflowError> {
        const DOING: &str = "listing what is due";
        let mut response = self
            .workflow_query(DOING, DUE_TIMERS, ("now", now.0))
            .await?
            .map_err(|refusal| unexpected(DOING, refusal))?;
        let mut rows: Vec<TimerRow> = response.take(0).map_err(|error| failed(DOING, &error))?;
        rows.sort_by(|a, b| (&a.run, a.ordinal).cmp(&(&b.run, b.ordinal)));
        rows.into_iter()
            .map(|row| {
                let timer: TimerRef = serde_json::from_str(&row.json).map_err(|_| {
                    WorkflowError::Backend(format!(
                        "a timer of run {} is stored as {} bytes that cannot be read",
                        row.run,
                        row.json.len()
                    ))
                })?;
                Ok(DueTimer {
                    run: RunId::new(row.run),
                    timer,
                    due_at: Timestamp(row.due_at),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_is_read_out_of_whatever_the_engine_wraps_it_in() {
        assert_eq!(
            Refusal::read("An error occurred: sovra-workflow/conflict/12"),
            Some(Refusal::Conflict { found: 12 })
        );
        assert_eq!(
            Refusal::read("sovra-workflow/conflict/0."),
            Some(Refusal::Conflict { found: 0 })
        );
        assert_eq!(
            Refusal::read("sovra-workflow/not-found"),
            Some(Refusal::NotFound)
        );
        assert_eq!(
            Refusal::read("x sovra-workflow/wrong-run y"),
            Some(Refusal::WrongRun)
        );
        assert_eq!(
            Refusal::read("sovra-workflow/stale-owner"),
            Some(Refusal::StaleOwner)
        );
        assert_eq!(
            Refusal::read("sovra-workflow/already-used"),
            Some(Refusal::AlreadyUsed)
        );
        assert_eq!(
            Refusal::read("sovra-workflow/in-progress"),
            Some(Refusal::InProgress)
        );
        // Anything else is the database's own failure, never a refusal.
        assert_eq!(Refusal::read("Transaction write conflict"), None);
        assert_eq!(Refusal::read("sovra-workflow/conflict/"), None);
        assert_eq!(Refusal::read("sovra-workflow/something-new"), None);
    }

    #[test]
    fn the_databases_words_are_cut_short_in_an_error() {
        let long = "é".repeat(ERROR_TEXT_BYTES);
        let WorkflowError::Backend(text) = failed("writing", &long) else {
            panic!("a database failure is a backend error");
        };
        assert!(text.starts_with("writing: é"));
        assert!(text.ends_with('…'));
        assert!(text.len() <= "writing: ".len() + ERROR_TEXT_BYTES + '…'.len_utf8());
    }
}
