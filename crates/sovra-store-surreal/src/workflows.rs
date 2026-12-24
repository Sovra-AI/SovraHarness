//! The [`WorkflowStore`] port on `SurrealDB`: where workflow runs are kept.
//!
//! Owns six tables. `workflow_entry` is the journal, one row for each entry.
//! `workflow_run` is one row for each run: the journal's head (how many entries,
//! the hash of the last), the highest owner on any entry, and whether the run is
//! still going. `workflow_wait` and `workflow_timer` are the rest of the run's
//! index, replaced whole with every entry. `workflow_trigger` records which event
//! started which run, and `workflow_counter` hands out owner numbers.
//!
//! Every write is one transaction: the entry, the head and the index reach the
//! disk together or not at all, and the checks that refuse an entry run inside
//! that same transaction. Two writers racing for one position touch the same
//! rows, so the engine lets one commit and the other is run again and refused.
//!
//! **An entry is kept as the text of its JSON, never as database values.** The
//! database has its own numbers, tells "missing" from "null" in its own way and
//! keeps the names of a row in its own order. A journal entry is named by the
//! hash of its exact content, so any of those would change what the entry is.
//! Text comes back byte for byte. Before an entry is written it is read back
//! from that text and its hash compared, so nothing that could not be read
//! again is ever stored.
//!
//! This adapter decides nothing about a run. It never folds a journal: the
//! index it writes is the one it is given.

use async_trait::async_trait;
use sovra_core::group::ContentHash;
use sovra_core::workflows::{
    DueTimer, JournalEntry, JournalHead, OpenWait, RunId, RunIndex, StartClaim, StoredJournal,
    TimerRef, TriggerEventId, WaitOpened, WorkflowError, WorkflowId, WorkflowStore,
};
use sovra_core::{MemoryError, Timestamp};
use surrealdb::IndexedResults;
use surrealdb::method::IntoVariables;
use surrealdb::types::SurrealValue;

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
DEFINE INDEX OVERWRITE workflow_run_started ON workflow_run FIELDS workflow, started_at;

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
CREATE $place CONTENT { run: $run, workflow: $workflow, trigger: $trigger, started_at: $started_at, count: 1, last: $hash, owner: $owner, in_progress: $in_progress } RETURN NONE;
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
UPDATE $place SET count = $seq + 1, last = $hash, owner = $owner, in_progress = $in_progress RETURN NONE;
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

/// The four questions the index answers. None of them names the journal table,
/// so finding what is waiting never reads an entry.
pub(crate) const RUNS_IN_PROGRESS: &str =
    "SELECT run, workflow FROM workflow_run WHERE in_progress = true;";
pub(crate) const RUNS_STARTED_SINCE: &str = "SELECT count() AS total FROM workflow_run WHERE workflow = $workflow AND started_at >= $since GROUP ALL;";
pub(crate) const OPEN_WAITS: &str = "SELECT run, workflow, ordinal, json FROM workflow_wait;";
pub(crate) const DUE_TIMERS: &str =
    "SELECT run, ordinal, due_at, json FROM workflow_timer WHERE due_at <= $now;";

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
struct OwnerRow {
    issued: i64,
}

/// Everything one write binds. `start_run` and `append` share it.
#[derive(SurrealValue)]
struct WriteBindings {
    run: String,
    /// The run the entry itself names, compared with `run` in the transaction.
    entry_run: String,
    workflow: String,
    trigger: String,
    started_at: i64,
    seq: i64,
    prev: Option<String>,
    owner: i64,
    hash: String,
    bytes: i64,
    json: String,
    in_progress: bool,
    waits: Vec<NewWait>,
    timers: Vec<NewTimer>,
}

/// An entry ready to be written: its text, and the hash of what that text reads
/// back as.
struct Sealed {
    json: String,
    hash: ContentHash,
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

/// The index as rows. It is written exactly as given: the adapter adds only
/// where each item stood, so it can hand them back in the same order.
fn index_rows(index: &RunIndex) -> Result<(Vec<NewWait>, Vec<NewTimer>), WorkflowError> {
    fn unwritable<E>(_: E) -> WorkflowError {
        WorkflowError::Backend("this run's index cannot be written".to_owned())
    }
    let mut bytes = 0_usize;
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
    Ok((waits, timers))
}

impl SurrealStore {
    /// Defines the workflow tables when this folder does not have them yet, or
    /// has an earlier definition of them. Called from `open`, after the tables
    /// every store carries.
    pub(crate) async fn apply_workflow_schema(&self) -> Result<(), MemoryError> {
        let wanted = schema::fingerprint(&[WORKFLOW_SCHEMA]);
        let recorded: Option<String> = self
            .query(
                "SELECT VALUE definitions FROM ONLY meta:workflow_schema;",
                surrealdb::types::Object::default(),
            )
            .await?
            .take(0)
            .map_err(|error| backend(&error))?;
        if recorded.as_deref() == Some(wanted.as_str()) {
            return Ok(());
        }
        self.query(
            &format!(
                "BEGIN TRANSACTION;\n{WORKFLOW_SCHEMA}\nUPSERT meta:workflow_schema SET definitions = $definitions;\nCOMMIT TRANSACTION;"
            ),
            ("definitions", wanted),
        )
        .await?;
        Ok(())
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
        let (waits, timers) = index_rows(index)?;
        let bindings = WriteBindings {
            run: named(run.as_str(), "run")?,
            entry_run: named(entry.run.as_str(), "run")?,
            workflow: workflow.to_owned(),
            trigger: trigger.to_owned(),
            started_at: entry.at.0,
            seq: stored(entry.seq, "the entry number")?,
            prev: entry.prev.map(|prev| prev.to_hex()),
            owner: stored(entry.owner, "the owner number")?,
            hash: sealed.hash.to_hex(),
            bytes: i64::try_from(sealed.json.len()).unwrap_or(i64::MAX),
            json: sealed.json.clone(),
            in_progress: index.in_progress,
            waits,
            timers,
        };
        Ok(self
            .workflow_query(doing, statements, bindings)
            .await?
            .map(|_| sealed))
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
            .workflow_query(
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
            Err(refusal @ (Refusal::NotFound | Refusal::StaleOwner)) => {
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
            Err(refusal @ Refusal::AlreadyUsed) => Err(unexpected(DOING, refusal)),
        }
    }

    async fn load(&self, run: &RunId) -> Result<StoredJournal, WorkflowError> {
        const DOING: &str = "reading a run";
        let mut response = self
            .workflow_query(DOING, LOAD, ("run", named(run.as_str(), "run")?))
            .await?
            .map_err(|refusal| unexpected(DOING, refusal))?;
        // `BEGIN` has a place of its own among the results, so the two reads
        // are the second and the third.
        let head: Option<HeadRow> = response.take(1).map_err(|error| failed(DOING, &error))?;
        let Some(head) = head else {
            return Err(WorkflowError::NotFound(run.to_string()));
        };
        let mut rows: Vec<EntryRow> = response.take(2).map_err(|error| failed(DOING, &error))?;
        // The order is part of what is handed back, so it does not rest on the
        // database's own ordering of a query.
        rows.sort_by_key(|row| row.position);
        let mut entries = Vec::with_capacity(rows.len());
        for row in rows {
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
        let last = head
            .last
            .as_deref()
            .map(ContentHash::from_hex)
            .transpose()
            .map_err(|_| failed(DOING, &"the stored hash of the last entry is not a hash"))?;
        Ok(StoredJournal {
            entries,
            head: JournalHead {
                count: read_back(head.count, "entry count")?,
                last,
            },
        })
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
