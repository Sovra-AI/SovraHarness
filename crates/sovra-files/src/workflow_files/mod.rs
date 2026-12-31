//! The file actions of a workflow, carried out on this computer's disks
//! behind the core [`WorkflowFiles`] port.
//!
//! Seven actions: list a folder, read a text file, copy, remove that copy,
//! move, move back, and make a folder. What each takes and gives back is
//! declared in `sovra_core::workflows`; this module only does it.
//!
//! - [`folder`] is the one way in: a folder is opened by its full location
//!   through no link, and a file by its one name from the folder that is open.
//! - [`change`] holds the actions that change a folder, [`read`] the two
//!   that only look.
//! - [`record`] is Sovra's own note of what it started and finished under
//!   each key, which is how the same call twice counts once and how a call
//!   nobody could vouch for is settled afterwards.
//! - [`fingerprint`] is the mark by which an undo knows the file its own step
//!   made.
//! - [`own`] keeps every action out of the folders Sovra keeps its own files
//!   in and the ones that hold passwords, sign-ins and programs that start by
//!   themselves, and says where a folder a person picked really is.
//!
//! Every answer is one of three: it happened, it did not happen, or nobody
//! can tell. Nothing here logs a name, a location or what a file holds. A name
//! or a location in a reason stands in the quotes `in_quotes` makes: it can say
//! anything, and none of it may read as Sovra's own words.

mod change;
mod faults;
mod fingerprint;
mod folder;
mod own;
mod read;
mod record;
#[cfg(test)]
mod tests;
mod unfinished;

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{BuildHasher as _, RandomState};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use sovra_core::workflow_files::{CallWatch, WorkflowFiles, inputs_refused, is_held_to_its_file};
use sovra_core::workflows::{
    ActionCall, ActionOutcome, ActionSpec, BuiltinAction, Covered, FileSeen, FilesSeen, RepeatKey,
    Value, in_quotes,
};
use sovra_core::{SharedVaultCipher, Timestamp};

use self::faults::Faults;
use self::fingerprint::Fingerprint;
use self::own::ClosedFolders;
use self::record::{Record, Records, Stage};

/// How a part of a call ended early.
#[derive(Debug)]
enum Halt {
    /// Nothing was changed, or everything that was has been taken back: the
    /// call did not happen. The reason is for a person.
    Refused(String),
    /// Something may have been changed: nobody can tell from here.
    Unsure(String),
    /// A test stopped the call here as a crash would, with nothing tidied
    /// up. Never made outside tests.
    Crashed,
}

const OUT_OF_TIME: &str =
    "The time this step was given ran out before it was finished, and nothing was changed.";
const STILL_RUNNING: &str = "This step is still being carried out.";
const RECORD_UNREADABLE: &str = "Sovra could not read its own record of this step, so it cannot \
                                 tell whether the step was already carried out.";
const NEVER_STARTED: &str = "Sovra has no record of starting this step, so nothing was changed.";
const READS_CHANGE_NOTHING: &str =
    "Reading changes nothing, so this step can simply be done again.";
/// What a call of a trial run is told when it would change a file or folder.
const ONLY_TRIED: &str = "This was only being tried, so Sovra did not change anything.";
/// What a trial run is told when it asks whether a call already happened.
const ONLY_TRIED_NOTHING_TO_FIND: &str =
    "This was only being tried, so Sovra changed nothing and has nothing to look for.";

fn out_of_time() -> Halt {
    Halt::Refused(OUT_OF_TIME.to_owned())
}

/// The reason for a call whose key an earlier call had already begun to
/// change something under: whatever this call found, that one may have done
/// more.
fn started_earlier(reason: &str) -> String {
    format!("Sovra started this step earlier and did not hear how it ended. {reason}")
}

/// `reason`, and what is left of a file that was being written, if anything.
fn and_left(reason: String, left: Option<String>) -> String {
    match left {
        // The reason may be that very thing.
        Some(left) if !reason.contains(&left) => format!("{reason} {left}"),
        Some(_) | None => reason,
    }
}

/// What the folders showed about an earlier start, said as that.
fn of_earlier_start(halt: Halt) -> Halt {
    match halt {
        Halt::Unsure(reason) => Halt::Unsure(started_earlier(&reason)),
        refused @ (Halt::Refused(_) | Halt::Crashed) => refused,
    }
}

/// The file actions, sorted by whether they change anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileAction {
    List,
    ReadText,
    Change(Changing),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Changing {
    Copy,
    RemoveCopy,
    Move,
    MoveBack,
    MakeFolder,
}

impl FileAction {
    fn of(action: BuiltinAction) -> Option<Self> {
        match action {
            BuiltinAction::FilesList => Some(Self::List),
            BuiltinAction::FilesReadText => Some(Self::ReadText),
            BuiltinAction::FilesCopy => Some(Self::Change(Changing::Copy)),
            BuiltinAction::FilesRemoveCopy => Some(Self::Change(Changing::RemoveCopy)),
            BuiltinAction::FilesMove => Some(Self::Change(Changing::Move)),
            BuiltinAction::FilesMoveBack => Some(Self::Change(Changing::MoveBack)),
            BuiltinAction::FilesMakeFolder => Some(Self::Change(Changing::MakeFolder)),
            BuiltinAction::NotifyShow
            | BuiltinAction::ChatSay
            | BuiltinAction::NoteSave
            | BuiltinAction::NoteRemove
            | BuiltinAction::AiAnswer
            | BuiltinAction::AiYesNo => None,
        }
    }
}

/// What a call was given, already checked against what its action takes.
struct Given<'a>(&'a BTreeMap<String, Value>);

impl<'a> Given<'a> {
    fn text(&self, name: &str) -> Result<&'a str, Halt> {
        self.maybe_text(name)
            .ok_or_else(|| Halt::Refused(format!("This step was not given {}.", in_quotes(name))))
    }

    fn maybe_text(&self, name: &str) -> Option<&'a str> {
        match self.0.get(name) {
            Some(Value::Text(text)) => Some(text),
            Some(Value::Number(_) | Value::YesNo(_) | Value::List(_) | Value::Record(_)) | None => {
                None
            }
        }
    }

    fn yes(&self, name: &str) -> bool {
        matches!(self.0.get(name), Some(Value::YesNo(true)))
    }
}

/// The name Sovra writes a file under while it is still writing it, in the
/// folder the file is going to.
///
/// It belongs to this one start of this one call on this computer. The call's
/// key does not: a workflow that starts at a set time on two computers has the
/// same key on both, and both may write into one shared folder. So the name
/// is new each time, and the note of the call holds it.
fn new_working_name(key: &RepeatKey) -> String {
    let mut name = blake3::Hasher::new();
    name.update(key.to_string().as_bytes());
    // Each of these begins with random numbers of the system's own.
    for part in 0..2_u8 {
        name.update(&RandomState::new().hash_one(part).to_le_bytes());
    }
    format!(".sovra-{}.part", &name.finalize().to_hex()[..32])
}

/// Whether `name` is one Sovra keeps for a file it is still writing. No step
/// may list, read, move or make one: it is half a file.
fn is_working_name(name: &str) -> bool {
    name.strip_prefix(".sovra-")
        .and_then(|rest| rest.strip_suffix(".part"))
        .is_some_and(|key| {
            key.len() == 32
                && key
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

fn refuse_working_name(name: &str) -> Result<(), Halt> {
    if is_working_name(name) {
        return Err(Halt::Refused(format!(
            "{} is a name Sovra keeps for a file it is still writing, so no step may use \
             it.",
            in_quotes(name)
        )));
    }
    Ok(())
}

/// How long turning local encryption on or off waits for the calls that are
/// going. No workflow begins another meanwhile.
const CALLS_END: Duration = Duration::from_secs(10);

/// A key that is being carried out right now. Dropping it says the call has
/// ended, however it ended.
struct Running<'a> {
    keys: &'a Mutex<BTreeSet<RepeatKey>>,
    ended: &'a Condvar,
    key: RepeatKey,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.key);
        self.ended.notify_all();
    }
}

/// The file actions of a workflow on this computer.
///
/// One of these is shared by every run. It keeps no folder open between
/// calls and holds no location: every call opens what it names.
#[derive(Debug)]
pub struct LocalWorkflowFiles {
    records: Records,
    /// The folders no workflow may be pointed at.
    closed: ClosedFolders,
    /// The keys being carried out right now, so one key is never worked on
    /// twice at once and a call that is still going is never called finished.
    running: Mutex<BTreeSet<RepeatKey>>,
    /// Rung each time one of them ends.
    ended: Condvar,
    /// When Sovra started: what the age of an old record is measured against.
    started: Timestamp,
    /// The old records are still to be cleared away. With local encryption
    /// that is not before they can be read.
    old_ones_wait: AtomicBool,
    faults: Faults,
}

impl LocalWorkflowFiles {
    /// `records` is a private folder of Sovra's own where a small note of
    /// each changing call is kept. It must be the same folder every time
    /// Sovra starts: a call is known never to have happened only because no
    /// note of it is there.
    ///
    /// `sovra_folders` are the folders Sovra keeps its own files in, those of
    /// its other profiles too. No workflow may be pointed at one of them, at
    /// a folder inside one, or at a folder that holds one. `records` is
    /// treated the same without being listed.
    ///
    /// `home` is the person's home folder. It is closed as a whole, and so
    /// are the folders in it that hold passwords, keys and sign-ins and the
    /// programs that start by themselves. Without it, those folders are still
    /// known by their names. The caller says where all of these are: nothing
    /// here looks them up.
    ///
    /// The notes of calls that finished long ago are cleared away here, once,
    /// measured against `now`. This reads `records`, so it belongs where
    /// Sovra starts and not on a thread that must not wait.
    pub fn new(
        records: PathBuf,
        sovra_folders: Vec<PathBuf>,
        home: Option<PathBuf>,
        now: Timestamp,
    ) -> Self {
        let mut own = sovra_folders;
        own.push(records.clone());
        let records = Records::new(records);
        // A record that cannot be kept private is refused when it is written.
        if let Err(error) = records.keep_private() {
            tracing::warn!(kind = ?error.kind(), "the folder of workflow file records could not be kept private");
        }
        let files = Self {
            records,
            closed: ClosedFolders::new(own, home),
            running: Mutex::new(BTreeSet::new()),
            ended: Condvar::new(),
            started: now,
            old_ones_wait: AtomicBool::new(true),
            faults: Faults::default(),
        };
        files.clear_old_records();
        files
    }

    /// Keeps the records as the rest of Sovra's data is kept: encrypted while
    /// local encryption is on, and out of reach while Sovra is locked. A step
    /// whose record cannot be read or written changes nothing.
    ///
    /// Sovra may have started locked, so the encrypted records of long ago are
    /// cleared away when the first record after that is written.
    #[must_use]
    pub fn with_vault(mut self, vault: SharedVaultCipher) -> Self {
        self.records.set_vault(vault);
        self.old_ones_wait = AtomicBool::new(true);
        self
    }

    /// Encrypts the records that are there, or brings them back to plain text.
    /// A call that is still going has a moment to end first: what it writes
    /// down would otherwise stay in the form it was begun in. Blocking.
    pub fn migrate_vault(&self, encrypt: bool) -> std::io::Result<()> {
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let (running, _) = self
            .ended
            .wait_timeout_while(running, CALLS_END, |running| !running.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
        if !running.is_empty() {
            return Err(std::io::Error::other(
                "A workflow is still working on a file. Try again when it is done.",
            ));
        }
        // No call begins before this is let go of.
        self.records.migrate(encrypt)
    }

    fn clear_old_records(&self) {
        if self.records.are_locked() || !self.old_ones_wait.swap(false, Ordering::Relaxed) {
            return;
        }
        let cleared = self.records.clear_old(self.started);
        if cleared > 0 {
            tracing::info!(cleared, "old workflow file records cleared away");
        }
    }

    fn enter(&self, key: RepeatKey) -> Option<Running<'_>> {
        let entered = self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key);
        // Made only for the call that got in: dropping one takes the key out
        // again, which a call that was turned away must never do.
        if entered {
            Some(Running {
                keys: &self.running,
                ended: &self.ended,
                key,
            })
        } else {
            None
        }
    }

    /// The record an earlier call with this key left, when it is this
    /// action's.
    fn earlier(&self, call: &ActionCall) -> Result<Option<Record>, Halt> {
        match self.records.read(&call.key) {
            Ok(Some(record)) if record.action == call.action.as_str() => Ok(Some(record)),
            Ok(Some(_)) => Err(Halt::Unsure(
                "Sovra's own record of this step is for a different action, so Sovra did nothing \
                 and cannot tell what was done before."
                    .to_owned(),
            )),
            Ok(None) => Ok(None),
            Err(error) => {
                tracing::warn!(kind = ?error.kind(), key = %call.key, "a workflow file record could not be read");
                Err(Halt::Unsure(RECORD_UNREADABLE.to_owned()))
            }
        }
    }

    /// Writes down, before anything is changed, that this call is about to
    /// change something. A call that cannot write this down changes nothing.
    ///
    /// `working` is the name of the file it has written, when it wrote one.
    fn note_started(
        &self,
        call: &ActionCall,
        mark: Option<&Fingerprint>,
        working: Option<&str>,
    ) -> Result<(), Halt> {
        self.note(
            call,
            &Record::started(call.action.as_str(), mark.map(Fingerprint::text), working),
        )
    }

    fn note(&self, call: &ActionCall, record: &Record) -> Result<(), Halt> {
        self.clear_old_records();
        self.records.write(&call.key, record).map_err(|error| {
            tracing::warn!(kind = ?error.kind(), key = %call.key, "a workflow file record could not be written");
            Halt::Refused(
                "Sovra could not write down what it was about to do, so it did nothing.".to_owned(),
            )
        })
    }

    /// Writes down that this call is about to write a file under the working
    /// name `working`. This is on the disk before the first byte of that file.
    fn note_writing(&self, call: &ActionCall, working: &str) -> Result<(), Halt> {
        self.note(call, &Record::writing(call.action.as_str(), working))
    }

    /// Writes down that this call finished and what it gave back. The call
    /// has happened whether or not this can be written: without it, a later
    /// question is answered from the folder itself.
    fn note_done(&self, call: &ActionCall, mark: Option<&Fingerprint>, result: &Value) {
        let record = Record::done(
            call.action.as_str(),
            mark.map(Fingerprint::text),
            result.clone(),
        );
        if let Err(error) = self.records.write(&call.key, &record) {
            tracing::warn!(kind = ?error.kind(), key = %call.key, "a finished workflow file step could not be written down");
        }
    }

    /// Takes back the note that this call was about to change something,
    /// because it is now known to have changed nothing.
    fn take_back_note(&self, call: &ActionCall) {
        if let Err(error) = self.records.forget(&call.key) {
            // The note stays, and a later question looks at the folder.
            tracing::warn!(kind = ?error.kind(), key = %call.key, "a workflow file record could not be removed");
        }
    }

    fn change(
        &self,
        kind: Changing,
        call: &ActionCall,
        given: &Given<'_>,
        watch: &CallWatch,
    ) -> Result<Value, Halt> {
        let Some(_running) = self.enter(call.key) else {
            return Err(Halt::Unsure(STILL_RUNNING.to_owned()));
        };
        let earlier = self.earlier(call)?;
        // The same key again is the same action: nothing more is done.
        if let Some(Record {
            stage: Stage::Done,
            result: Some(result),
            ..
        }) = &earlier
        {
            return Ok(result.clone());
        }
        // One that was cut off while it wrote its file gave nothing a name.
        // Once what it wrote is gone, this is a first start like any other.
        let earlier = match earlier {
            Some(Record {
                stage: Stage::Writing,
                working,
                ..
            }) => {
                self.clear_cut_off(kind, call, working.as_deref())
                    .map_err(Halt::Refused)?;
                self.take_back_note(call);
                None
            }
            other => other,
        };
        let started = earlier.is_some();
        let ended = match kind {
            Changing::Copy => self.copy(call, given, watch, earlier.as_ref()),
            Changing::RemoveCopy => self.remove_copy(call, given, watch),
            Changing::Move => self.move_file(call, given, watch, earlier.as_ref()),
            Changing::MoveBack => self.move_back(call, given, watch, earlier.as_ref()),
            Changing::MakeFolder => self.make_folder(call, given, watch, started),
        };
        match (ended, &earlier) {
            // An earlier call with this key had begun to change something.
            // That this one was refused does not say what that one did, and
            // the note of that one stays.
            (Err(Halt::Refused(reason)), Some(earlier)) => {
                // What that one left was cleared away before this one wrote
                // anything. A file this one could not clear away is named in
                // the last note, and has to be named in this one too.
                let last = self.records.read(&call.key).ok().flatten();
                let earlier = &match last.and_then(|note| note.working) {
                    Some(name) => earlier.clone().with_working(name),
                    None => earlier.clone(),
                };
                let _ = self.note(call, earlier);
                let left = self.left_by(kind, call, earlier);
                Err(Halt::Unsure(started_earlier(&and_left(reason, left))))
            }
            (ended, Some(_) | None) => ended,
        }
    }

    /// Looks at the folders to see how far a call got that started and never
    /// said it finished. It changes nothing.
    fn settle(&self, kind: Changing, given: &Given<'_>, started: &Record) -> Result<Value, Halt> {
        // Nobody is waiting on a deadline here that this could outlast: the
        // caller holds its own.
        let watch = CallWatch::new();
        match kind {
            Changing::Copy => self.copy_settled(given, started, &watch),
            Changing::RemoveCopy => self.remove_copy_settled(given),
            Changing::Move => self.move_settled(&self.moving(given)?, started, &watch),
            Changing::MoveBack => self.move_settled(&self.moving_back(given)?, started, &watch),
            Changing::MakeFolder => self.make_folder_settled(given),
        }
    }
}

/// The spec of a file action, or the outcome for a call that is not one.
fn file_action(call: &ActionCall) -> Result<(FileAction, ActionSpec), ActionOutcome> {
    BuiltinAction::named(&call.action)
        .and_then(|action| Some((FileAction::of(action)?, action.spec())))
        .ok_or_else(|| ActionOutcome::DidNotHappen {
            reason: format!(
                "{} is not something Sovra does with files.",
                in_quotes(call.action.as_str())
            ),
        })
}

fn outcome(spec: &ActionSpec, ended: Result<Value, Halt>) -> ActionOutcome {
    match ended {
        Ok(result) => ActionOutcome::happened(spec, result),
        Err(Halt::Refused(reason)) => ActionOutcome::DidNotHappen { reason },
        Err(Halt::Unsure(reason)) => ActionOutcome::CannotTell { reason },
        Err(Halt::Crashed) => ActionOutcome::CannotTell {
            reason: "This step was stopped part-way.".to_owned(),
        },
    }
}

impl WorkflowFiles for LocalWorkflowFiles {
    fn carry_out(&self, call: &ActionCall, watch: &CallWatch) -> ActionOutcome {
        let (action, spec) = match file_action(call) {
            Ok(found) => found,
            Err(outcome) => return outcome,
        };
        // A trial run changes nothing. Whoever hands a call here already
        // refuses a change for a trial; this refuses it again where the
        // change would be made, by what this code does for each action and
        // not by what the call says of itself.
        if call.trial {
            match action {
                FileAction::List | FileAction::ReadText => {}
                FileAction::Change(_) => {
                    return ActionOutcome::DidNotHappen {
                        reason: ONLY_TRIED.to_owned(),
                    };
                }
            }
        }
        if let Some(reason) = inputs_refused(&spec, &call.inputs) {
            return ActionOutcome::DidNotHappen { reason };
        }
        let given = Given(&call.inputs);
        let ended = match action {
            FileAction::List => self.list(&given, watch),
            FileAction::ReadText => self.read_text(&given, watch),
            FileAction::Change(kind) => self.change(kind, call, &given, watch),
        };
        outcome(&spec, ended)
    }

    fn look(&self, covers: &Covered, watch: &CallWatch) -> Option<FilesSeen> {
        let action = BuiltinAction::named(&covers.action).filter(|it| is_held_to_its_file(*it))?;
        // What a step would be refused is not looked at for a question either.
        if inputs_refused(&action.spec(), &covers.inputs).is_some() {
            return Some(FilesSeen::NOT_READ);
        }
        let given = Given(&covers.inputs);
        let seen = |folder| {
            self.seen(&given, folder, watch)
                .unwrap_or(FileSeen::NotRead)
        };
        Some(FilesSeen {
            file: Some(seen("from")),
            replaces: given.yes("replace").then(|| seen("into")),
        })
    }

    fn real_folder(&self, location: &str) -> Result<String, String> {
        self.real_place(location)
    }

    fn clear_away(&self, call: &ActionCall) {
        // Nothing was written for a trial run.
        if call.trial {
            return;
        }
        let Ok((FileAction::Change(kind), _)) = file_action(call) else {
            return;
        };
        // A call that is still going clears up after itself.
        let Some(_running) = self.enter(call.key) else {
            return;
        };
        let cleared = match self.earlier(call) {
            Ok(Some(Record {
                stage: Stage::Writing,
                working,
                ..
            })) => self.clear_cut_off(kind, call, working.as_deref()),
            Ok(Some(record)) => match self.left_by(kind, call, &record) {
                Some(left) => Err(left),
                // The note of a start stays: it may have done more.
                None => return,
            },
            // Without its record nobody knows what the call was doing, and
            // whose a file in the folder is.
            Ok(None) | Err(_) => return,
        };
        match cleared {
            Ok(()) => self.take_back_note(call),
            // Never what is in it: the names of a person's files stay out of
            // the log.
            Err(_) => {
                tracing::info!(key = %call.key, "a part of a workflow file is still there");
            }
        }
    }

    fn already_happened(&self, call: &ActionCall) -> ActionOutcome {
        // Nothing was changed for a trial run, so no record of it is looked
        // for and no folder is opened.
        if call.trial {
            return ActionOutcome::CannotTell {
                reason: ONLY_TRIED_NOTHING_TO_FIND.to_owned(),
            };
        }
        let (action, spec) = match file_action(call) {
            Ok(found) => found,
            Err(outcome) => return outcome,
        };
        let kind = match action {
            FileAction::List | FileAction::ReadText => {
                return ActionOutcome::DidNotHappen {
                    reason: READS_CHANGE_NOTHING.to_owned(),
                };
            }
            FileAction::Change(kind) => kind,
        };
        let cannot_tell = |reason: &str| ActionOutcome::CannotTell {
            reason: reason.to_owned(),
        };
        let Some(_running) = self.enter(call.key) else {
            return cannot_tell(STILL_RUNNING);
        };
        let started = match self.earlier(call) {
            // Written before the first change, so no note means no change.
            Ok(None) => {
                return ActionOutcome::DidNotHappen {
                    reason: NEVER_STARTED.to_owned(),
                };
            }
            // Written before the file was given its name.
            Ok(Some(Record {
                stage: Stage::Writing,
                working,
                ..
            })) => {
                return ActionOutcome::DidNotHappen {
                    reason: self.cut_off(kind, call, working.as_deref()),
                };
            }
            Ok(Some(Record {
                stage: Stage::Done,
                result: Some(result),
                ..
            })) => return ActionOutcome::happened(&spec, result),
            Ok(Some(started)) => started,
            Err(Halt::Refused(reason) | Halt::Unsure(reason)) => return cannot_tell(&reason),
            Err(Halt::Crashed) => return cannot_tell(RECORD_UNREADABLE),
        };
        if let Some(reason) = inputs_refused(&spec, &call.inputs) {
            return cannot_tell(&reason);
        }
        // A call that started may have changed something. Whatever the
        // folders show, short of the finished thing, is "cannot tell".
        let settled = self.settle(kind, &Given(&call.inputs), &started);
        let left = self.left_by(kind, call, &started);
        match settled {
            Ok(result) => ActionOutcome::happened(&spec, result),
            Err(Halt::Refused(reason) | Halt::Unsure(reason)) => {
                cannot_tell(&started_earlier(&and_left(reason, left)))
            }
            Err(Halt::Crashed) => cannot_tell("This step was stopped part-way."),
        }
    }
}
