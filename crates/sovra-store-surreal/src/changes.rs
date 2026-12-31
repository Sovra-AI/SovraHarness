//! What changed since the encrypted file was last written whole.
//!
//! With local encryption on, the database is in memory and `memory.sve1` holds
//! all of it. Writing that file again for every change costs more the more is
//! saved. So a change is added to a second file beside it, the changes file, and
//! the whole one is written again only now and then. Databases have long kept
//! themselves this way: a snapshot, and an append-only file of what came after.
//!
//! **Which rows changed** is noted by the database itself. An event on every
//! table puts the changed row's id into the table [`MARKS`], in the very
//! transaction that changes the row. What is written down is every noted row as
//! it is now, read in one transaction, so a record never holds half of a
//! transaction.
//!
//! **One record** is two numbers and an `SVE1` envelope. The envelope is bound to
//! the encrypted file it belongs to, by that file's hash, and to its place in the
//! line. A record that was changed, moved, left out or taken from another file
//! does not open.
//!
//! **A record that is cut short at the end** was never reported as saved: a save
//! returns only after its record is on the disk. It is passed over. Each record
//! waits for the one before it, so only the last one can be like that. Anything
//! else that does not open is an error, and nothing is deleted.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};
use sovra_core::vault::is_encrypted_blob;
use sovra_core::{MemoryError, SharedVaultCipher, VaultError};
use surrealdb::Surreal;
use surrealdb::engine::any::Any;
use surrealdb::types::{Object, RecordId, ToSql as _, Value};
use zeroize::Zeroizing;

use crate::encrypted::{ENCRYPTED_SNAPSHOT_NAME, private_file, vault_error};
use crate::{SurrealStore, backend, ensure_ok, schema};

/// Holds the id of every row that changed and is not on the disk yet, and names
/// the events that put it there.
pub(crate) const MARKS: &str = "unkept";
const DOMAIN: &str = "memory/changes";
const NAME_START: &str = "memory.changes-";
const NAME_END: &str = ".sve1";
/// The length of a record and the same number with every bit turned over, so a
/// damaged length is not taken for a record that was cut short.
const HEADER: usize = 16;

/// The database statement that notes every change of a row of `table`.
pub(crate) fn marking(table: &str) -> String {
    format!(
        "DEFINE EVENT OVERWRITE {MARKS} ON TABLE {table} WHEN true \
         THEN (CREATE {MARKS} SET row = $after.id ?? $before.id RETURN NONE);"
    )
}

/// Whether `name` is a changes file, of this encrypted file or an earlier one.
pub(crate) fn is_changes_file(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| name.starts_with(NAME_START) && name.ends_with(NAME_END))
}

/// Which encrypted file a changes file belongs to: the hash of all its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BaseId(String);

impl BaseId {
    pub(crate) fn of(ciphertext: &[u8]) -> Self {
        use std::fmt::Write as _;

        let hash = Sha256::digest(ciphertext);
        Self(hash.iter().fold(String::new(), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        }))
    }

    pub(crate) fn changes_file(&self, dir: &Path) -> PathBuf {
        dir.join(format!("{NAME_START}{}{NAME_END}", &self.0[..16]))
    }

    fn aad(&self, place: u64) -> Vec<u8> {
        format!("memory.changes:{}:{place}", self.0).into_bytes()
    }
}

/// Removes the changes files that belong to an encrypted file other than `base`.
/// What one of them holds is in the present file already, or never counted.
pub(crate) fn remove_others(dir: &Path, base: Option<&BaseId>) {
    let keep = base.map(|base| base.changes_file(dir));
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if is_changes_file(&entry.file_name())
            && keep.as_ref() != Some(&path)
            && let Err(error) = fs::remove_file(&path)
        {
            tracing::warn!(%error, "an old memory changes file could not be removed");
        }
    }
}

/// Refuses to start empty where there is a changes file with something in it and
/// the encrypted file it belongs to is gone. The first writing ever that was
/// stopped leaves an empty one.
pub(crate) fn refuse_what_lost_its_file(dir: &Path) -> Result<(), MemoryError> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    let holds_something = entries.flatten().any(|entry| {
        is_changes_file(&entry.file_name())
            && entry.metadata().map_or(true, |metadata| metadata.len() > 0)
    });
    if holds_something {
        return Err(MemoryError::Backend(format!(
            "What Sovra saved is missing: {ENCRYPTED_SNAPSHOT_NAME}. \
             Put the memory folder back from a backup."
        )));
    }
    Ok(())
}

/// Makes the empty changes file of `base`. It is there before the encrypted file
/// it belongs to is, so a missing one always means that something was lost.
pub(crate) fn create(dir: &Path, base: &BaseId) -> std::io::Result<()> {
    private_file(OpenOptions::new().write(true).create(true).truncate(true))
        .open(base.changes_file(dir))?
        .sync_all()
}

/// The rows of one record: the ids of those that are gone, and the id and content
/// of those that are there, plain rows and links between rows apart.
type Rows = (Vec<String>, Vec<(String, String)>, Vec<(String, String)>);

/// How one row is in the end, after every record that names it.
enum Last {
    Gone,
    Row(String),
    Link(String),
}

/// What a changes file holds.
pub(crate) struct Recorded {
    rows: BTreeMap<String, Last>,
    places: u64,
    bytes: u64,
    /// The last record was cut short. The file cannot be added to.
    cut_short: bool,
}

impl Recorded {
    pub(crate) fn read(
        dir: &Path,
        vault: &SharedVaultCipher,
        base: &BaseId,
    ) -> Result<Self, MemoryError> {
        let path = base.changes_file(dir);
        let raw = fs::read(&path).map_err(|error| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            MemoryError::Backend(if error.kind() == ErrorKind::NotFound {
                format!(
                    "The newest changes to what Sovra saved are missing: {name}. \
                     Put that file back from a backup."
                )
            } else {
                format!("read memory changes {name}: {error}")
            })
        })?;
        let mut recorded = Self {
            rows: BTreeMap::new(),
            places: 0,
            bytes: 0,
            cut_short: false,
        };
        let mut rest = raw.as_slice();
        while !rest.is_empty() {
            let Some((record, after)) = next_record(rest)? else {
                recorded.cut_short = true;
                break;
            };
            match vault.decrypt_strict(DOMAIN, &base.aad(recorded.places), record) {
                Ok(plain) => recorded.add(&Zeroizing::new(plain))?,
                Err(error @ (VaultError::Locked | VaultError::Unavailable(_))) => {
                    return Err(vault_error(error));
                }
                // Its length was on the disk before its content was.
                Err(_) if after.is_empty() => {
                    recorded.cut_short = true;
                    break;
                }
                Err(_) => return Err(damaged()),
            }
            recorded.places += 1;
            recorded.bytes += (rest.len() - after.len()) as u64;
            rest = after;
        }
        if recorded.cut_short {
            tracing::warn!("the last change to memory was cut short before it was saved");
        }
        Ok(recorded)
    }

    fn add(&mut self, plain: &[u8]) -> Result<(), MemoryError> {
        let (gone, rows, links): Rows = serde_json::from_slice(plain).map_err(|_| damaged())?;
        self.rows
            .extend(gone.into_iter().map(|id| (id, Last::Gone)));
        self.rows
            .extend(rows.into_iter().map(|(id, row)| (id, Last::Row(row))));
        self.rows
            .extend(links.into_iter().map(|(id, link)| (id, Last::Link(link))));
        Ok(())
    }

    /// Brings `db`, which holds the encrypted file, to where the last record
    /// leaves it. Each row is written once, however often it changed.
    pub(crate) async fn apply(&self, db: &Surreal<Any>) -> Result<(), MemoryError> {
        if self.rows.is_empty() {
            return Ok(());
        }
        if let Err(error) = run(db, &self.statements(false)).await {
            // Two rows that traded a value only one row may have at a time: each
            // is emptied first then, so the order does not matter.
            tracing::debug!(%error, "applying memory changes again with every row emptied first");
            run(db, &self.statements(true)).await?;
        }
        Ok(())
    }

    fn statements(&self, emptied_first: bool) -> Zeroizing<String> {
        let mut sql = String::from("OPTION IMPORT;\n");
        let mut add = |parts: &[&str]| {
            for part in parts {
                sql.push_str(part);
            }
            sql.push_str(" RETURN NONE;\n");
        };
        // A row that goes takes the links to it along, so links come last. A link
        // is made anew: one that is there cannot be given other ends.
        for (id, last) in &self.rows {
            match last {
                Last::Gone | Last::Link(_) => add(&["DELETE ", id]),
                Last::Row(_) if emptied_first => add(&["UPSERT ", id, " CONTENT {}"]),
                Last::Row(_) => {}
            }
        }
        for (id, last) in &self.rows {
            if let Last::Row(row) = last {
                add(&["UPSERT ", id, " CONTENT ", row]);
            }
        }
        for last in self.rows.values() {
            if let Last::Link(link) = last {
                add(&["INSERT RELATION ", link]);
            }
        }
        Zeroizing::new(sql)
    }
}

async fn run(db: &Surreal<Any>, sql: &str) -> Result<(), MemoryError> {
    ensure_ok(db.query(sql).await.map_err(|error| backend(&error))?).map(|_| ())
}

fn damaged() -> MemoryError {
    MemoryError::Backend(
        "The newest changes to what Sovra saved are damaged. \
         Put the memory folder back from a backup."
            .into(),
    )
}

/// A record, and what comes after it.
type Cut<'a> = (&'a [u8], &'a [u8]);

/// The first record of `rest` and what comes after it. `None` when it was cut
/// short.
fn next_record(rest: &[u8]) -> Result<Option<Cut<'_>>, MemoryError> {
    let Some((header, after)) = rest.split_at_checked(HEADER) else {
        return Ok(None);
    };
    let number = |half: &[u8]| {
        half.iter()
            .fold(0_u64, |all, byte| all << 8 | u64::from(*byte))
    };
    let (length, turned_over) = (number(&header[..8]), number(&header[8..]));
    if length != !turned_over {
        // After a power cut a disk may have the new size of a file and only some
        // of what was written there. With a whole record behind it, though, this
        // one was on the disk once.
        let is_header = |at: usize| {
            rest[at..]
                .split_at_checked(HEADER)
                .is_some_and(|(header, _)| number(&header[..8]) == !number(&header[8..]))
        };
        return if (1..rest.len()).any(is_header) {
            Err(damaged())
        } else {
            Ok(None)
        };
    }
    Ok(usize::try_from(length)
        .ok()
        .and_then(|length| after.split_at_checked(length)))
}

/// The tables of a database and everything defined on them, as text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Definitions {
    tables: Vec<String>,
    /// The tables whose rows are links between rows.
    links: HashSet<String>,
    /// The tables that do not note their changes.
    unmarked: Vec<String>,
    fingerprint: String,
}

/// The changes file that is being added to.
pub(crate) struct ChangesFile {
    base: BaseId,
    path: PathBuf,
    places: u64,
    bytes: u64,
    /// The size at which everything is written whole again.
    pub(crate) full_at: u64,
    /// As they are in the encrypted file. The changes file holds rows only, so it
    /// is of no use once a definition is another.
    definitions: Definitions,
}

/// Below this, writing everything again saves nothing worth having.
const FULL_AT_LEAST: u64 = 4 * 1024 * 1024;

impl ChangesFile {
    /// The empty file made by [`create`].
    pub(crate) fn new(dir: &Path, base: BaseId, base_bytes: u64, definitions: Definitions) -> Self {
        Self {
            path: base.changes_file(dir),
            base,
            places: 0,
            bytes: 0,
            full_at: base_bytes.max(FULL_AT_LEAST),
            definitions,
        }
    }

    /// Goes on after what `recorded` read. `None` when that file cannot be added
    /// to.
    pub(crate) fn after(mut self, recorded: &Recorded) -> Option<Self> {
        self.places = recorded.places;
        self.bytes = recorded.bytes;
        (!recorded.cut_short).then_some(self)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.places == 0
    }

    pub(crate) fn is_full(&self) -> bool {
        self.bytes >= self.full_at
    }

    /// Adds one record, and returns once it is on the disk. After an error
    /// nothing more may be added: what the file ends with is not known.
    fn add(&mut self, vault: &SharedVaultCipher, plain: &[u8]) -> Result<(), MemoryError> {
        let sealed = vault
            .encrypt_for(DOMAIN, &self.base.aad(self.places), plain)
            .map_err(vault_error)?;
        only_encrypted(&sealed)?;
        let length = sealed.len() as u64;
        let mut record = Vec::with_capacity(HEADER + sealed.len());
        record.extend_from_slice(&length.to_be_bytes());
        record.extend_from_slice(&(!length).to_be_bytes());
        record.extend_from_slice(&sealed);
        // Opened each time and never made here: a file that is gone, or that is
        // not as this left it, must not be added to.
        let written = OpenOptions::new()
            .append(true)
            .open(&self.path)
            .and_then(|mut file| {
                if file.metadata()?.len() != self.bytes {
                    return Err(std::io::Error::other("something else changed it"));
                }
                file.write_all(&record)?;
                file.sync_data()
            });
        written.map_err(|error| MemoryError::Backend(format!("write memory changes: {error}")))?;
        self.places += 1;
        self.bytes += record.len() as u64;
        Ok(())
    }
}

/// A vault that was switched off in the middle gives back what it was given.
pub(crate) fn only_encrypted(sealed: &[u8]) -> Result<(), MemoryError> {
    if is_encrypted_blob(sealed) {
        Ok(())
    } else {
        Err(MemoryError::Unavailable("Sovra is locked".into()))
    }
}

/// The rows that changed and are not on the disk yet.
struct Unkept {
    marks: Vec<RecordId>,
    rows: Vec<RecordId>,
    now: BTreeMap<String, Object>,
}

impl Unkept {
    fn record(&mut self, links: &HashSet<String>) -> Result<Zeroizing<Vec<u8>>, MemoryError> {
        let mut record: Rows = (Vec::new(), Vec::new(), Vec::new());
        for row in &self.rows {
            let id = row.to_sql();
            match self.now.remove(&id) {
                None => record.0.push(id),
                Some(now) => {
                    let content = Value::Object(now).to_sql();
                    if links.contains(row.table.as_str()) {
                        record.2.push((id, content));
                    } else {
                        record.1.push((id, content));
                    }
                }
            }
        }
        serde_json::to_vec(&record)
            .map(Zeroizing::new)
            .map_err(|error| MemoryError::Backend(error.to_string()))
    }
}

/// Reads the definitions of `tables` and the list of all tables. `None` when one
/// of `tables` is gone.
async fn defined(db: &Surreal<Any>, tables: &[String]) -> Result<Option<Definitions>, MemoryError> {
    let sql: String = std::iter::once("INFO FOR DB;".to_owned())
        .chain(
            tables
                .iter()
                .map(|table| format!("INFO FOR TABLE {table};")),
        )
        .collect();
    let mut response = db.query(sql).await.map_err(|error| backend(&error))?;
    if !response.take_errors().is_empty() {
        return Ok(None);
    }
    let mut parts = Vec::with_capacity(tables.len() + 1);
    let mut all = Object::default();
    let mut unmarked = Vec::new();
    for at in 0..=tables.len() {
        let part: Value = response.take(at).map_err(|error| backend(&error))?;
        parts.push(part.to_sql());
        let Value::Object(mut info) = part else {
            continue;
        };
        if let Some(table) = at.checked_sub(1).map(|at| &tables[at]) {
            let marked = matches!(info.get("events"), Some(Value::Object(events)) if events.contains_key(MARKS));
            if !marked && table != MARKS {
                unmarked.push(table.clone());
            }
        } else if let Some(Value::Object(found)) = info.remove("tables") {
            all = found;
        }
    }
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let is_link = |definition: &Value| matches!(definition, Value::String(text) if text.contains(" TYPE RELATION"));
    Ok(Some(Definitions {
        links: all
            .iter()
            .filter(|(_, definition)| is_link(definition))
            .map(|(name, _)| name.clone())
            .collect(),
        tables: all.keys().cloned().collect(),
        unmarked,
        fingerprint: schema::fingerprint(&parts),
    }))
}

/// The definitions of every table there is.
pub(crate) async fn definitions(db: &Surreal<Any>) -> Result<Definitions, MemoryError> {
    let mut tables = Vec::new();
    // The first time finds the names. A table that comes or goes meanwhile is
    // looked for again.
    for _ in 0..8 {
        match defined(db, &tables).await? {
            Some(found) if found.tables == tables => return Ok(found),
            Some(found) => tables = found.tables,
            None => tables.clear(),
        }
    }
    Err(MemoryError::Backend(
        "The memory tables keep changing; retry this operation.".into(),
    ))
}

/// Has every table note its changes, and forgets what was noted before.
pub(crate) async fn start_marking(db: &Surreal<Any>) -> Result<(), MemoryError> {
    let start = format!("DEFINE TABLE OVERWRITE {MARKS} SCHEMALESS; DELETE {MARKS} RETURN NONE;");
    run(db, &start).await?;
    definitions(db).await?.mark(db).await?;
    Ok(())
}

/// Takes the noting of changes out of a database that is no longer encrypted.
pub(crate) async fn stop_marking(db: &Surreal<Any>) -> Result<(), MemoryError> {
    let sql: String = definitions(db)
        .await?
        .tables
        .iter()
        .filter(|table| *table != MARKS)
        .map(|table| format!("REMOVE EVENT IF EXISTS {MARKS} ON TABLE {table};"))
        .chain([format!("REMOVE TABLE IF EXISTS {MARKS};")])
        .collect();
    run(db, &sql).await
}

impl Definitions {
    /// Has the tables note their changes that did not. Says whether there were
    /// any.
    pub(crate) async fn mark(&self, db: &Surreal<Any>) -> Result<bool, MemoryError> {
        if self.unmarked.is_empty() {
            return Ok(false);
        }
        let sql: String = self.unmarked.iter().map(|table| marking(table)).collect();
        run(db, &sql).await?;
        Ok(true)
    }
}

impl SurrealStore {
    async fn unkept(&self) -> Result<Unkept, MemoryError> {
        // One statement, so one transaction: every row is as the same moment left
        // it.
        let found: Option<Object> = self
            .query(
                &format!(
                    "{{ LET $marks = SELECT id, row FROM {MARKS}; \
                     LET $rows = array::distinct($marks.row); \
                     RETURN {{ marks: $marks.id, rows: $rows, now: (SELECT * FROM $rows) }}; }};"
                ),
                Object::default(),
            )
            .await?
            .take(0)
            .map_err(|error| backend(&error))?;
        let mut found = found.unwrap_or_default().into_inner();
        let mut list = |name: &str| match found.remove(name) {
            Some(Value::Array(list)) => list.into_vec(),
            _ => Vec::new(),
        };
        let ids = |list: Vec<Value>| -> Vec<RecordId> {
            list.into_iter()
                .filter_map(|value| match value {
                    Value::RecordId(id) => Some(id),
                    _ => None,
                })
                .collect()
        };
        let now = list("now")
            .into_iter()
            .filter_map(|value| match value {
                Value::Object(row) => {
                    let id = match row.get("id") {
                        Some(Value::RecordId(id)) => id.to_sql(),
                        _ => return None,
                    };
                    Some((id, row))
                }
                _ => None,
            })
            .collect();
        Ok(Unkept {
            marks: ids(list("marks")),
            rows: ids(list("rows")),
            now,
        })
    }

    /// The notes there are now. What they are about is in every copy of the
    /// database made from here on.
    pub(crate) async fn marks(&self) -> Result<Vec<RecordId>, MemoryError> {
        self.query(&format!("SELECT VALUE id FROM {MARKS};"), Object::default())
            .await?
            .take(0)
            .map_err(|error| backend(&error))
    }

    /// Forgets notes about rows that are on the disk. One that stays is written
    /// down once more, which changes nothing.
    pub(crate) async fn forget_marks(&self, marks: Vec<RecordId>) {
        if !marks.is_empty()
            && let Err(error) = self
                .query("DELETE $marks RETURN NONE;", ("marks", marks))
                .await
        {
            tracing::debug!(%error, "saved memory changes are still noted as unsaved");
        }
    }

    /// Adds every change that is not on the disk to `file`. `Ok(None)` when the
    /// whole encrypted file has to be written instead. Gives back the notes about
    /// what is on the disk now.
    pub(crate) async fn add_changes(
        &self,
        vault: &SharedVaultCipher,
        file: &mut ChangesFile,
    ) -> Result<Option<Vec<RecordId>>, MemoryError> {
        let mut unkept = self.unkept().await?;
        // Read after the rows: a row that says a definition is there is only
        // written down when that definition is in the encrypted file.
        let now = defined(&self.db, &file.definitions.tables).await?;
        if now.as_ref() != Some(&file.definitions) {
            return Ok(None);
        }
        if unkept.rows.is_empty() {
            return Ok(Some(unkept.marks));
        }
        let record = unkept.record(&file.definitions.links)?;
        file.add(vault, &record)?;
        Ok(Some(unkept.marks))
    }
}
