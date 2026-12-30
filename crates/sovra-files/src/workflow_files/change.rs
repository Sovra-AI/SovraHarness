//! The file actions that change a folder: copy, remove that copy, move, move
//! back, and make a folder.
//!
//! Each one goes the same way. It looks first and refuses in plain words
//! while nothing is changed. It writes down that it is about to change
//! something. It asks the shared watch whether anyone still waits, and stops
//! when nobody does. Then it makes the change in one step that cannot land on
//! another file, and writes down that it finished.
//!
//! A file that has to be written is written under a working name in the
//! folder it is going to, put on the disk, and only then given its own name.
//! So a crash leaves the folder as it was or as it was meant to be, and never
//! half a file under the name the step was asked for. The part under the
//! working name is written down before its first byte and cleared away
//! afterwards (`unfinished`).

use std::io::{self, Read as _, Seek as _, Write as _};

use cap_std::fs::{File, Metadata, Permissions};
use sovra_core::workflow_files::CallWatch;
use sovra_core::workflows::{ActionCall, FileSeen, FilesSeen, TextRule, Value, in_quotes};

use super::faults::Point;
use super::fingerprint::{CHUNK, Fingerprint, Marking, ReadStop, of_file};
use super::folder::{
    Folder, Opened, Placed, Seen, create_new, look, open_file, place_new, place_over,
    still_as_found, still_names, sync_folder,
};
use super::record::Record;
use super::unfinished::clear;
use super::{
    Given, Halt, LocalWorkflowFiles, new_working_name, of_earlier_start, out_of_time,
    refuse_working_name, started_earlier,
};

/// What a copy and a move give back: the name the file has where it now is,
/// and the mark its undo knows it by.
fn copied(name: &str, mark: &Fingerprint) -> Value {
    Value::record([
        ("file", Value::text(name)),
        ("fingerprint", Value::text(mark.text())),
    ])
}

/// What an action that gives nothing back gives back.
fn nothing() -> Value {
    Value::record([])
}

fn made(made: bool, location: &str) -> Value {
    Value::record([
        ("made", Value::YesNo(made)),
        ("folder", Value::text(location)),
    ])
}

/// Why the name `name` in `folder` cannot be given to a new file.
fn taken(seen: &Seen, name: &str, folder: &Folder) -> String {
    let what = match seen {
        Seen::File(_) => "a file",
        Seen::Folder => "a folder",
        Seen::Link => "a link",
        Seen::Other | Seen::Nothing => "something",
    };
    format!(
        "There is already {what} called {} in {}, and Sovra never writes over \
         anything.",
        in_quotes(name),
        in_quotes(folder.name())
    )
}

fn cannot_look(folder: &Folder) -> Halt {
    Halt::Refused(format!(
        "Sovra could not look in {}.",
        in_quotes(folder.name())
    ))
}

/// What `name` in `folder` is now, for the words of a refusal.
fn seen_now(folder: &Folder, name: &str) -> Seen {
    look(&folder.dir, name).unwrap_or(Seen::Other)
}

fn in_both(file: &str, from: &Folder, into: &Folder) -> String {
    format!(
        "{} is now in both {} and {}: Sovra put it in the second and could not \
         then take it out of the first.",
        in_quotes(file),
        in_quotes(from.name()),
        in_quotes(into.name())
    )
}

/// The same, when the original was left because it is no longer what was
/// copied.
fn in_both_and_changed(file: &str, from: &Folder, into: &Folder) -> String {
    let so = in_both(file, from, into);
    format!(
        "{}, because the first one changed while it was being moved.",
        so.trim_end_matches('.')
    )
}

fn no_mark_in_record() -> Halt {
    Halt::Unsure(
        "Sovra's own record of this step does not say which file it was working on.".to_owned(),
    )
}

/// The mark of everything in an open file.
fn mark_of(
    opened: &mut Opened,
    name: &str,
    folder: &Folder,
    watch: &CallWatch,
) -> Result<Fingerprint, Halt> {
    of_file(&mut opened.file, watch).map_err(|stop| match stop {
        ReadStop::OutOfTime => out_of_time(),
        ReadStop::Failed(kind) => {
            tracing::debug!(?kind, "a workflow file could not be read to its end");
            Halt::Refused(format!(
                "Sovra could not read {} in {}.",
                in_quotes(name),
                in_quotes(folder.name())
            ))
        }
    })
}

/// Refuses when `mark` is not the mark of the file a person was asked about.
fn as_asked(
    asked: Option<&FilesSeen>,
    mark: &Fingerprint,
    file: &str,
    folder: &Folder,
) -> Result<(), Halt> {
    match asked.and_then(|asked| asked.refuses(&mark.text(), file, folder.name())) {
        Some(why) => Err(Halt::Refused(why)),
        None => Ok(()),
    }
}

/// What a move that replaces was found to land on, for one that a person was
/// asked about.
enum InTheWay {
    /// Nobody was asked what may be replaced, or nothing may be: the step
    /// that places the file decides alone.
    NotAsked,
    Nothing,
    /// The very file a person was asked about.
    This(Metadata),
}

impl InTheWay {
    /// Whether that is still so, directly before the file is placed.
    fn is_still(&self, into: &Folder, file: &str) -> bool {
        match self {
            Self::NotAsked => true,
            Self::Nothing => matches!(look(&into.dir, file), Ok(Seen::Nothing)),
            Self::This(found) => still_as_found(&into.dir, file, found),
        }
    }
}

/// Why a file that was looked at a moment ago is not touched after all.
fn at_the_last_moment(file: &str, folder: &Folder) -> String {
    format!(
        "{} in {} was changed at the last moment, so Sovra left it alone.",
        in_quotes(file),
        in_quotes(folder.name())
    )
}

/// Whether a file that is written anew may still be run as a program when the
/// one it is made from may.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MayRun {
    /// It is the same file somewhere else, or a copy beside it.
    AsBefore,
    /// It is a copy in another folder. A step that files things away does not
    /// put programs there.
    No,
}

/// What the new file may be used for: what the one it is made from may, for
/// the same people. It never runs with somebody else's rights.
#[cfg(unix)]
fn permissions_like(original: &Permissions, may_run: MayRun) -> Permissions {
    use cap_std::fs::PermissionsExt as _;
    let mode = original.mode() & 0o777;
    Permissions::from_mode(match may_run {
        MayRun::AsBefore => mode,
        MayRun::No => mode & !0o111,
    })
}

/// Windows decides by a file's name whether it is a program, and by its folder
/// who may use it. Only "read only" goes with the file.
#[cfg(not(unix))]
fn permissions_like(original: &Permissions, _may_run: MayRun) -> Permissions {
    original.clone()
}

/// Where a file is about to be written.
struct Writing<'a> {
    into: &'a Folder,
    /// The working name it is written under. It is in the call's note.
    name: String,
    may_run: MayRun,
}

/// Said when `file` in `into` is not what Sovra put there a moment ago.
fn changed_meanwhile(file: &str, into: &Folder) -> String {
    format!(
        "Something else changed {} at the same moment, so Sovra cannot be sure what is now in {}.",
        in_quotes(file),
        in_quotes(into.name())
    )
}

/// A file written under its working name, whole and on the disk.
struct Staged {
    name: String,
    mark: Fingerprint,
    /// The file itself, still open. While it is, no other file on that disk
    /// can be taken for it.
    file: File,
}

impl Staged {
    /// Whether `name` in `folder` means the file that was written, and not
    /// another one of that name.
    fn is_called(&self, name: &str, folder: &Folder) -> bool {
        self.file
            .metadata()
            .is_ok_and(|written| still_names(&folder.dir, name, &written))
    }

    /// Why the file Sovra wrote in `into` is not given its own name. `alone`
    /// says what Sovra did when nothing has its working name any more, and
    /// `beside` when something else has.
    fn lost(&self, into: &Folder, alone: &str, beside: &str) -> Halt {
        let place = in_quotes(into.name());
        Halt::Refused(
            if matches!(look(&into.dir, &self.name), Ok(Seen::Nothing)) {
                format!(
                    "The file Sovra was writing in {place} was taken away before it was finished, so \
                 Sovra {alone}."
                )
            } else {
                format!(
                    "What is called {} in {place} is no longer the file Sovra was writing, so Sovra \
                 {beside}.",
                    in_quotes(&self.name)
                )
            },
        )
    }
}

/// Why writing the working file stopped.
enum Fill {
    OutOfTime,
    Read(io::ErrorKind),
    Write(io::Error),
    Crashed,
}

/// What a folder holds under a name, measured against one mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    Nothing,
    /// The very file the mark is of.
    It,
    /// Something else: other content, a folder, a link.
    Else,
}

/// What the two folders of a move show about a move that had started.
enum Evidence {
    /// The file is where it was going and no longer where it came from.
    Finished,
    /// The file is in both folders.
    InBoth,
    /// The file is where it came from, and the move can simply be made.
    NotYet,
    /// Neither: someone has been here since, and the reason says what is
    /// there now.
    Unclear(String),
}

/// One move, forwards or back.
pub(super) struct Moving<'a> {
    file: &'a str,
    from: Folder,
    into: Folder,
    /// Replace an ordinary file of the same name. Never when moving back.
    replace: bool,
    /// The mark the file must still have. Only when moving back.
    expected: Option<Fingerprint>,
}

impl LocalWorkflowFiles {
    /// Clears away the working name beside a file that has its own name now.
    /// The step is done with or without it, and why it stayed is in the log.
    fn clear_beside(&self, into: &Folder, working: Option<&str>) {
        if let Some(name) = working {
            let _ = clear(into, name, &self.faults);
        }
    }

    /// Copies everything in `source` into `out`, working out its mark on the
    /// way, and waits until it is on the disk.
    fn fill(
        &self,
        source: &mut File,
        out: &mut File,
        watch: &CallWatch,
    ) -> Result<Fingerprint, Fill> {
        source.rewind().map_err(|error| Fill::Read(error.kind()))?;
        let mut marking = Marking::new();
        let mut chunk = vec![0; CHUNK];
        let mut first = true;
        loop {
            if watch.stopped() {
                return Err(Fill::OutOfTime);
            }
            let read = match source.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(Fill::Read(error.kind())),
            };
            out.write_all(&chunk[..read]).map_err(Fill::Write)?;
            marking.take(&chunk[..read]);
            if std::mem::take(&mut first) {
                self.faults
                    .reach(Point::TempPartWritten)
                    .map_err(|_| Fill::Crashed)?;
            }
        }
        // The bytes reach the disk before the name does.
        out.sync_all().map_err(Fill::Write)?;
        Ok(marking.finish())
    }

    /// Writes `source` where `to` says. The caller has written down that it
    /// does. On any failure the working file is
    /// cleared away again before this returns.
    fn stage(
        &self,
        call: &ActionCall,
        source: &mut Opened,
        what: &str,
        to: Writing<'_>,
        watch: &CallWatch,
    ) -> Result<Staged, Halt> {
        let Writing {
            into,
            name,
            may_run,
        } = to;
        let place = into.name();
        let cannot_write = |error: &io::Error| {
            tracing::debug!(kind = ?error.kind(), "a workflow working file could not be written");
            match error.kind() {
                io::ErrorKind::PermissionDenied => {
                    format!("Sovra is not allowed to put files in {}.", in_quotes(place))
                }
                io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => format!(
                    "There is not enough room on the disk to put {} in {}.",
                    in_quotes(what),
                    in_quotes(place)
                ),
                _ => format!(
                    "Sovra could not write {} into {}.",
                    in_quotes(what),
                    in_quotes(place)
                ),
            }
        };
        let give_up = |why: String| self.give_up(call, into, &name, Halt::Refused(why));
        let mut out =
            create_new(&into.dir, &name).map_err(|error| give_up(cannot_write(&error)))?;
        self.faults.reach(Point::TempCreated)?;
        let mark = match self.fill(&mut source.file, &mut out, watch) {
            Ok(mark) => mark,
            Err(Fill::Crashed) => return Err(Halt::Crashed),
            Err(stop) => {
                drop(out);
                return Err(match stop {
                    Fill::OutOfTime => give_up(super::OUT_OF_TIME.to_owned()),
                    Fill::Read(kind) => {
                        tracing::debug!(?kind, "a workflow file could not be read to its end");
                        give_up(format!("Sovra could not read all of {}.", in_quotes(what)))
                    }
                    Fill::Write(error) => give_up(cannot_write(&error)),
                    Fill::Crashed => Halt::Crashed,
                });
            }
        };
        self.faults.reach(Point::BeforePermissions)?;
        let allowed = self.allow(&out, permissions_like(&source.found.permissions(), may_run));
        if let Err(kind) = allowed {
            drop(out);
            tracing::debug!(
                ?kind,
                "a workflow working file could not be given its permissions"
            );
            return Err(give_up(format!(
                "Sovra could not set who may use {} in {}, so it did not put it \
                 there.",
                in_quotes(what),
                in_quotes(place)
            )));
        }
        self.faults.reach(Point::TempSynced)?;
        Ok(Staged {
            name,
            mark,
            file: out,
        })
    }

    /// Gives an open working file the permissions it is to have.
    ///
    /// The file is Sovra's own, made a moment ago, so only a disk that keeps
    /// no permissions says that this is not allowed: a memory stick, for one.
    /// There the disk gives every file the same, and there is nothing to set.
    /// Any other failure leaves it unknown who may use the file, and it is
    /// then not put there.
    fn allow(&self, file: &File, permissions: Permissions) -> Result<(), io::ErrorKind> {
        if self.faults.fails(Point::BeforePermissions) {
            return Err(io::ErrorKind::Other);
        }
        match file
            .set_permissions(permissions)
            .map_err(|error| error.kind())
        {
            Ok(()) | Err(io::ErrorKind::PermissionDenied | io::ErrorKind::Unsupported) => Ok(()),
            Err(kind) => Err(kind),
        }
    }

    /// The mark an earlier call with this key wrote down before it changed
    /// anything.
    fn mark_in(started: &Record) -> Result<Fingerprint, Halt> {
        started
            .fingerprint
            .as_deref()
            .and_then(Fingerprint::parse)
            .ok_or_else(no_mark_in_record)
    }

    /// What `name` in `folder` is, measured against `mark`.
    fn holds(
        &self,
        folder: &Folder,
        name: &str,
        mark: &Fingerprint,
        watch: &CallWatch,
    ) -> Result<Holds, Halt> {
        match look(&folder.dir, name) {
            Ok(Seen::Nothing) => Ok(Holds::Nothing),
            // A file of another size is another file, without reading it.
            Ok(Seen::File(found)) if found.len() != mark.size() => Ok(Holds::Else),
            Ok(Seen::File(_)) => {
                let mut opened = open_file(folder, name, &self.faults)?;
                if mark_of(&mut opened, name, folder, watch)? == *mark {
                    Ok(Holds::It)
                } else {
                    Ok(Holds::Else)
                }
            }
            Ok(Seen::Folder | Seen::Link | Seen::Other) => Ok(Holds::Else),
            Err(_) => Err(Halt::Unsure(format!(
                "Sovra could not look in {}.",
                in_quotes(folder.name())
            ))),
        }
    }

    /// What `given` names as its file, in the folder its input `folder`
    /// names, for a question that is about to be asked. It opens nothing that
    /// a step may not open.
    pub(super) fn seen(
        &self,
        given: &Given<'_>,
        folder: &str,
        watch: &CallWatch,
    ) -> Result<FileSeen, Halt> {
        let file = given.text("file")?;
        refuse_working_name(file)?;
        let folder = self.open_folder(given.text(folder)?)?;
        match look(&folder.dir, file).map_err(|_| cannot_look(&folder))? {
            Seen::Nothing => Ok(FileSeen::NotThere),
            Seen::File(_) | Seen::Folder | Seen::Link | Seen::Other => {
                let mut opened = open_file(&folder, file, &self.faults)?;
                let mark = mark_of(&mut opened, file, &folder, watch)?;
                Ok(FileSeen::There { mark: mark.text() })
            }
        }
    }

    /// What the move `call` would replace, `seen` being what is there now.
    /// Refused when that is not what the person was asked about.
    fn in_the_way(
        &self,
        call: &ActionCall,
        plan: &Moving<'_>,
        seen: &Seen,
        watch: &CallWatch,
    ) -> Result<InTheWay, Halt> {
        let Some(asked) = call
            .asked_about
            .as_ref()
            .filter(|asked| plan.replace && asked.replaces.is_some())
        else {
            return Ok(InTheWay::NotAsked);
        };
        match seen {
            Seen::Nothing => Ok(InTheWay::Nothing),
            Seen::File(_) | Seen::Folder | Seen::Link | Seen::Other => {
                let mut opened = open_file(&plan.into, plan.file, &self.faults)?;
                let mark = mark_of(&mut opened, plan.file, &plan.into, watch)?.text();
                match asked.refuses_replacing(Some(&mark), plan.file, plan.into.name()) {
                    Some(why) => Err(Halt::Refused(why)),
                    None => Ok(InTheWay::This(opened.found)),
                }
            }
        }
    }

    // ---- files.copy ------------------------------------------------------

    /// `files.copy`: a copy of a file under a new name, never over anything.
    pub(super) fn copy(
        &self,
        call: &ActionCall,
        given: &Given<'_>,
        watch: &CallWatch,
        earlier: Option<&Record>,
    ) -> Result<Value, Halt> {
        let file = given.text("file")?;
        let name = given.text("name")?;
        refuse_working_name(file)?;
        refuse_working_name(name)?;
        let from = self.open_folder(given.text("from")?)?;
        let into = self.open_folder(given.text("into")?)?;
        if let Some(started) = earlier
            && let Some(mark) = self
                .copy_there(started, &into, name, watch)
                .map_err(of_earlier_start)?
        {
            // An earlier call with this key made the copy and never got to
            // say so. Its working name may still be beside the copy.
            self.clear_beside(&into, started.working.as_deref());
            let result = copied(name, &mark);
            self.note_done(call, Some(&mark), &result);
            return Ok(result);
        }
        let mut source = open_file(&from, file, &self.faults)?;
        // For the words only: the step that gives the copy its name is what
        // refuses a name that is taken.
        let seen = look(&into.dir, name).map_err(|_| cannot_look(&into))?;
        if !matches!(seen, Seen::Nothing) {
            return Err(Halt::Refused(taken(&seen, name, &into)));
        }
        let asked = call
            .asked_about
            .as_ref()
            .filter(|asked| asked.file.is_some());
        // Read once more than a copy needs, so that nothing at all is written
        // for a file nobody said yes to.
        if asked.is_some() {
            let mark = mark_of(&mut source, file, &from, watch)?;
            as_asked(asked, &mark, file, &from)?;
        }
        self.clear_earlier(earlier, &into)?;
        let working = new_working_name(&call.key);
        self.note_writing(call, &working)?;
        self.faults.reach(Point::RecordWriting)?;
        if !watch.begin_changes() {
            self.take_back_note(call);
            return Err(out_of_time());
        }
        // The folder the file is already in is one it may already run from.
        let may_run = if from.trail.last() == into.trail.last() {
            MayRun::AsBefore
        } else {
            MayRun::No
        };
        let to = Writing {
            into: &into,
            name: working,
            may_run,
        };
        let staged = self.stage(call, &mut source, file, to, watch)?;
        let give_up = |halt: Halt| self.give_up(call, &into, &staged.name, halt);
        // What was really copied is what counts: the file may have been
        // written to since it was read above.
        as_asked(asked, &staged.mark, file, &from)
            .and_then(|()| self.note_started(call, Some(&staged.mark), Some(&staged.name)))
            .map_err(give_up)?;
        self.faults.reach(Point::RecordStarted)?;
        // The last look before the step that cannot be taken back.
        if watch.stopped() {
            return Err(give_up(out_of_time()));
        }
        self.faults.reach(Point::BeforePublish)?;
        // Only what was written here gets the name, whoever else uses this
        // folder.
        if !staged.is_called(&staged.name, &into) {
            self.take_back_note(call);
            let not_put = format!(
                "did not put {} in {}",
                in_quotes(name),
                in_quotes(into.name())
            );
            return Err(staged.lost(&into, &not_put, &format!("left it there and {not_put}")));
        }
        match place_new(&into.dir, &staged.name, &into.dir, name, &self.faults)? {
            Placed::Done => {}
            // The copy has its name. Only Sovra's working name is left
            // beside it, and a second try at removing that costs nothing.
            Placed::Both => self.clear_beside(&into, Some(&staged.name)),
            Placed::NameTaken => {
                let seen = seen_now(&into, name);
                return Err(give_up(Halt::Refused(taken(&seen, name, &into))));
            }
            Placed::OtherDisk | Placed::Failed(_) => {
                return Err(give_up(Halt::Refused(format!(
                    "Sovra could not put {} in {}.",
                    in_quotes(name),
                    in_quotes(into.name())
                ))));
            }
        }
        self.faults.reach(Point::Published)?;
        sync_folder(&into.dir);
        let result = copied(name, &staged.mark);
        self.note_done(call, Some(&staged.mark), &result);
        self.faults.reach(Point::RecordDone)?;
        Ok(result)
    }

    /// Whether the copy a started call was making is there: its mark when it
    /// is, `None` when nothing has its name, and "cannot tell" when something
    /// else does.
    fn copy_there(
        &self,
        started: &Record,
        into: &Folder,
        name: &str,
        watch: &CallWatch,
    ) -> Result<Option<Fingerprint>, Halt> {
        let mark = Self::mark_in(started)?;
        match self.holds(into, name, &mark, watch)? {
            Holds::It => Ok(Some(mark)),
            Holds::Nothing => Ok(None),
            Holds::Else => Err(Halt::Unsure(format!(
                "What is called {} in {} is not the file Sovra was copying.",
                in_quotes(name),
                in_quotes(into.name())
            ))),
        }
    }

    pub(super) fn copy_settled(
        &self,
        given: &Given<'_>,
        started: &Record,
        watch: &CallWatch,
    ) -> Result<Value, Halt> {
        let name = given.text("name")?;
        let into = self.open_folder(given.text("into")?)?;
        match self.copy_there(started, &into, name, watch)? {
            Some(mark) => Ok(copied(name, &mark)),
            // It may have been made and removed again since.
            None => Err(Halt::Unsure(format!(
                "There is no file called {} in {} now.",
                in_quotes(name),
                in_quotes(into.name())
            ))),
        }
    }

    // ---- files.remove_copy -----------------------------------------------

    /// `files.remove_copy`: removes the copy a step made, and only while it
    /// is still exactly that copy.
    pub(super) fn remove_copy(
        &self,
        call: &ActionCall,
        given: &Given<'_>,
        watch: &CallWatch,
    ) -> Result<Value, Halt> {
        let file = given.text("file")?;
        refuse_working_name(file)?;
        let folder = self.open_folder(given.text("folder")?)?;
        let place = folder.name();
        let Some(expected) = Fingerprint::parse(given.text("fingerprint")?) else {
            return Err(Halt::Refused(format!(
                "Sovra cannot tell which file this step made, so it left {} in \
                 {} alone.",
                in_quotes(file),
                in_quotes(place)
            )));
        };
        let seen = look(&folder.dir, file).map_err(|_| cannot_look(&folder))?;
        if matches!(seen, Seen::Nothing) {
            // A copy that is already gone counts as removed.
            self.note_done(call, Some(&expected), &nothing());
            return Ok(nothing());
        }
        let mut copy = open_file(&folder, file, &self.faults)?;
        if mark_of(&mut copy, file, &folder, watch)? != expected {
            return Err(Halt::Refused(format!(
                "{} in {} has changed since Sovra copied it there, so Sovra \
                 left it alone.",
                in_quotes(file),
                in_quotes(place)
            )));
        }
        self.note_started(call, Some(&expected), None)?;
        self.faults.reach(Point::RecordStarted)?;
        if !watch.begin_changes() {
            self.take_back_note(call);
            return Err(out_of_time());
        }
        self.faults.reach(Point::BeforeRemove)?;
        // It must still be the file that was read: something else may have
        // taken the name since, or have been written to it.
        if !still_as_found(&folder.dir, file, &copy.found) {
            self.take_back_note(call);
            return Err(Halt::Refused(at_the_last_moment(file, &folder)));
        }
        let removed = if self.faults.fails(Point::BeforeRemove) {
            Err(io::ErrorKind::Other)
        } else {
            folder.dir.remove_file(file).map_err(|error| error.kind())
        };
        match removed {
            Ok(()) | Err(io::ErrorKind::NotFound) => {}
            Err(kind) => {
                tracing::debug!(?kind, "a workflow copy could not be removed");
                self.take_back_note(call);
                return Err(Halt::Refused(format!(
                    "Sovra could not remove {} from {}.",
                    in_quotes(file),
                    in_quotes(place)
                )));
            }
        }
        self.faults.reach(Point::Removed)?;
        sync_folder(&folder.dir);
        self.note_done(call, Some(&expected), &nothing());
        self.faults.reach(Point::RecordDone)?;
        Ok(nothing())
    }

    pub(super) fn remove_copy_settled(&self, given: &Given<'_>) -> Result<Value, Halt> {
        let file = given.text("file")?;
        let folder = self.open_folder(given.text("folder")?)?;
        match look(&folder.dir, file) {
            Ok(Seen::Nothing) => Ok(nothing()),
            Ok(Seen::File(_) | Seen::Folder | Seen::Link | Seen::Other) => {
                Err(Halt::Unsure(format!(
                    "Something called {} is in {} now.",
                    in_quotes(file),
                    in_quotes(folder.name())
                )))
            }
            Err(_) => Err(cannot_look(&folder)),
        }
    }

    // ---- files.move and files.move_back ----------------------------------

    /// The move `files.move` was asked for.
    pub(super) fn moving<'a>(&self, given: &Given<'a>) -> Result<Moving<'a>, Halt> {
        let file = given.text("file")?;
        refuse_working_name(file)?;
        Ok(Moving {
            file,
            from: self.open_folder(given.text("from")?)?,
            into: self.open_folder(given.text("into")?)?,
            replace: given.yes("replace"),
            expected: None,
        })
    }

    /// The move `files.move_back` was asked for: out of where the file was
    /// moved to, back into where it came from.
    pub(super) fn moving_back<'a>(&self, given: &Given<'a>) -> Result<Moving<'a>, Halt> {
        let file = given.text("file")?;
        refuse_working_name(file)?;
        let Some(expected) = Fingerprint::parse(given.text("fingerprint")?) else {
            return Err(Halt::Refused(format!(
                "Sovra cannot tell which file this step moved, so it left {} where it is.",
                in_quotes(file)
            )));
        };
        Ok(Moving {
            file,
            from: self.open_folder(given.text("out_of")?)?,
            into: self.open_folder(given.text("back_into")?)?,
            replace: false,
            expected: Some(expected),
        })
    }

    /// `files.move`: a file from one folder into another. Onto a file of the
    /// same name only when told to replace.
    pub(super) fn move_file(
        &self,
        call: &ActionCall,
        given: &Given<'_>,
        watch: &CallWatch,
        earlier: Option<&Record>,
    ) -> Result<Value, Halt> {
        let plan = self.moving(given)?;
        let mark = self.carry_move(call, &plan, watch, earlier)?;
        let result = copied(plan.file, &mark);
        self.note_done(call, Some(&mark), &result);
        self.faults.reach(Point::RecordDone)?;
        Ok(result)
    }

    /// `files.move_back`: puts a moved file back, and only while it is still
    /// exactly the file that was moved.
    pub(super) fn move_back(
        &self,
        call: &ActionCall,
        given: &Given<'_>,
        watch: &CallWatch,
        earlier: Option<&Record>,
    ) -> Result<Value, Halt> {
        let plan = self.moving_back(given)?;
        let mark = self.carry_move(call, &plan, watch, earlier)?;
        self.note_done(call, Some(&mark), &nothing());
        self.faults.reach(Point::RecordDone)?;
        Ok(nothing())
    }

    pub(super) fn move_settled(
        &self,
        plan: &Moving<'_>,
        started: &Record,
        watch: &CallWatch,
    ) -> Result<Value, Halt> {
        let mark = Self::mark_in(started)?;
        match self.move_evidence(plan, &mark, watch)? {
            Evidence::Finished if plan.expected.is_some() => Ok(nothing()),
            Evidence::Finished => Ok(copied(plan.file, &mark)),
            Evidence::InBoth => Err(Halt::Unsure(format!(
                "{} is in both {} and {}.",
                in_quotes(plan.file),
                in_quotes(plan.from.name()),
                in_quotes(plan.into.name())
            ))),
            // It may have been moved and moved back again since.
            Evidence::NotYet => Err(Halt::Unsure(format!(
                "{} is in {} now.",
                in_quotes(plan.file),
                in_quotes(plan.from.name())
            ))),
            Evidence::Unclear(why) => Err(Halt::Unsure(why)),
        }
    }

    fn move_evidence(
        &self,
        plan: &Moving<'_>,
        mark: &Fingerprint,
        watch: &CallWatch,
    ) -> Result<Evidence, Halt> {
        let here = self.holds(&plan.from, plan.file, mark, watch)?;
        let there = self.holds(&plan.into, plan.file, mark, watch)?;
        let (file, from, into) = (plan.file, plan.from.name(), plan.into.name());
        Ok(match (here, there) {
            (Holds::Nothing, Holds::It) => Evidence::Finished,
            (Holds::It, Holds::It) => Evidence::InBoth,
            (Holds::It, Holds::Nothing) => Evidence::NotYet,
            // A move that replaces has not been made while the file it would
            // replace is still there.
            (Holds::It, Holds::Else) if plan.replace => Evidence::NotYet,
            (Holds::Nothing, Holds::Nothing) => Evidence::Unclear(format!(
                "{} is now in neither {} nor {}.",
                in_quotes(file),
                in_quotes(from),
                in_quotes(into)
            )),
            (Holds::It | Holds::Nothing | Holds::Else, Holds::Else)
            | (Holds::Else, Holds::Nothing | Holds::It) => Evidence::Unclear(format!(
                "What is called {} in {} or in {} is no longer the file \
                 Sovra was moving.",
                in_quotes(file),
                in_quotes(from),
                in_quotes(into)
            )),
        })
    }

    /// Takes the original out of the folder it came from, once the file is
    /// known to be in the folder it was going to.
    ///
    /// `source` is the original as it was before it was read. It is removed
    /// only while it is still exactly that: whatever was written to it since
    /// is in no other file. When it is not, both files stay, and a person
    /// decides.
    fn remove_source(&self, plan: &Moving<'_>, source: &Opened) -> Result<(), Halt> {
        let (file, from, into) = (plan.file, &plan.from, &plan.into);
        self.faults.reach(Point::BeforeRemoveSource)?;
        // Somebody else took it away. The file is where it was going.
        if matches!(look(&from.dir, file), Ok(Seen::Nothing)) {
            return Ok(());
        }
        if !still_as_found(&from.dir, file, &source.found) {
            return Err(Halt::Unsure(in_both_and_changed(file, from, into)));
        }
        if self.faults.fails(Point::BeforeRemoveSource) || from.dir.remove_file(file).is_err() {
            return Err(Halt::Unsure(in_both(file, from, into)));
        }
        Ok(())
    }

    fn carry_move(
        &self,
        call: &ActionCall,
        plan: &Moving<'_>,
        watch: &CallWatch,
        earlier: Option<&Record>,
    ) -> Result<Fingerprint, Halt> {
        let (file, from, into) = (plan.file, &plan.from, &plan.into);
        if let Some(started) = earlier {
            let mark = Self::mark_in(started)?;
            match self
                .move_evidence(plan, &mark, watch)
                .map_err(of_earlier_start)?
            {
                Evidence::Finished => {
                    self.clear_beside(into, started.working.as_deref());
                    return Ok(mark);
                }
                Evidence::InBoth => {
                    self.clear_beside(into, started.working.as_deref());
                    // An earlier call got the file there and stopped before
                    // it took it from here. Finishing is all that is left. The
                    // original is read again, so that what is removed is what
                    // was copied and nothing written to it since.
                    let mut source = open_file(from, file, &self.faults)?;
                    if mark_of(&mut source, file, from, watch)? != mark {
                        return Err(Halt::Unsure(in_both_and_changed(file, from, into)));
                    }
                    self.remove_source(plan, &source)?;
                    sync_folder(&from.dir);
                    return Ok(mark);
                }
                Evidence::NotYet => {}
                Evidence::Unclear(why) => return Err(Halt::Unsure(started_earlier(&why))),
            }
        }
        if let Some(expected) = &plan.expected
            && matches!(look(&from.dir, file), Ok(Seen::Nothing))
        {
            // A file that is already back counts as moved back.
            return match self.holds(into, file, expected, watch)? {
                Holds::It => Ok(expected.clone()),
                Holds::Nothing | Holds::Else => Err(Halt::Refused(format!(
                    "There is no file called {} in {} any more, so there is nothing \
                     to move back.",
                    in_quotes(file),
                    in_quotes(from.name())
                ))),
            };
        }
        let mut source = open_file(from, file, &self.faults)?;
        if from.location == into.location {
            return Err(Halt::Refused(format!(
                "{} is already in {}.",
                in_quotes(file),
                in_quotes(into.name())
            )));
        }
        let mark = mark_of(&mut source, file, from, watch)?;
        if let Some(expected) = &plan.expected
            && mark != *expected
        {
            return Err(Halt::Refused(format!(
                "{} in {} has changed since Sovra moved it there, so Sovra left it \
                 where it is.",
                in_quotes(file),
                in_quotes(from.name())
            )));
        }
        as_asked(call.asked_about.as_ref(), &mark, file, from)?;
        // For the words only: the step that moves the file is what refuses a
        // name that is taken.
        let seen = look(&into.dir, file).map_err(|_| cannot_look(into))?;
        match (&seen, plan.replace) {
            (Seen::Nothing, true | false) | (Seen::File(_), true) => {}
            (Seen::Folder | Seen::Link | Seen::Other, true) => {
                return Err(Halt::Refused(format!(
                    "{} in {} is not an ordinary file, so Sovra will not replace it.",
                    in_quotes(file),
                    in_quotes(into.name())
                )));
            }
            (Seen::File(_) | Seen::Folder | Seen::Link | Seen::Other, false) => {
                return Err(Halt::Refused(Self::name_taken(plan, &seen)));
            }
        }
        let in_the_way = self.in_the_way(call, plan, &seen, watch)?;
        self.clear_earlier(earlier, into)?;
        self.note_started(call, Some(&mark), None)?;
        self.faults.reach(Point::RecordStarted)?;
        if !watch.begin_changes() {
            self.take_back_note(call);
            return Err(out_of_time());
        }
        self.faults.reach(Point::BeforePlace)?;
        // The last look before the step that cannot be taken back.
        if call.asked_about.is_some() && !still_as_found(&from.dir, file, &source.found) {
            self.take_back_note(call);
            return Err(Halt::Refused(at_the_last_moment(file, from)));
        }
        if !in_the_way.is_still(into, file) {
            self.take_back_note(call);
            return Err(Halt::Refused(at_the_last_moment(file, into)));
        }
        let placed = if self.faults.other_disk() {
            Placed::OtherDisk
        } else if plan.replace {
            place_over(&from.dir, file, &into.dir, file)
        } else {
            place_new(&from.dir, file, &into.dir, file, &self.faults)?
        };
        match placed {
            Placed::Done => {
                // What arrived must be the file that was read.
                if !still_names(&into.dir, file, &source.found) {
                    return Err(Halt::Unsure(changed_meanwhile(file, into)));
                }
                self.faults.reach(Point::Placed)?;
            }
            Placed::Both => return Err(Halt::Unsure(in_both(file, from, into))),
            Placed::NameTaken => {
                self.take_back_note(call);
                return Err(Halt::Refused(Self::name_taken(plan, &seen_now(into, file))));
            }
            Placed::Failed(kind) => {
                self.take_back_note(call);
                return Err(Halt::Refused(Self::could_not_move(plan, kind)));
            }
            Placed::OtherDisk => {
                self.move_across(call, plan, &mut source, &mark, &in_the_way, watch)?;
            }
        }
        sync_folder(&from.dir);
        sync_folder(&into.dir);
        Ok(mark)
    }

    /// Why a move cannot land: the name is taken where the file is going.
    fn name_taken(plan: &Moving<'_>, seen: &Seen) -> String {
        if plan.expected.is_some() {
            format!(
                "Something else called {} is now in {}, so Sovra left the one in {} \
                 where it is.",
                in_quotes(plan.file),
                in_quotes(plan.into.name()),
                in_quotes(plan.from.name())
            )
        } else {
            taken(seen, plan.file, &plan.into)
        }
    }

    fn could_not_move(plan: &Moving<'_>, kind: io::ErrorKind) -> String {
        tracing::debug!(?kind, "a workflow file could not be moved");
        let (file, from, into) = (plan.file, plan.from.name(), plan.into.name());
        match kind {
            io::ErrorKind::PermissionDenied => format!(
                "Sovra is not allowed to move {} out of {} or into {}.",
                in_quotes(file),
                in_quotes(from),
                in_quotes(into)
            ),
            _ => format!(
                "Sovra could not move {} from {} into {}.",
                in_quotes(file),
                in_quotes(from),
                in_quotes(into)
            ),
        }
    }

    /// A move between two disks. No disk can do that in one step, so it is
    /// done in an order that never leaves the file in neither folder: copied
    /// under a working name, put on the disk, given its name, and only then
    /// taken out of the folder it came from. Anything that goes wrong after
    /// the file has its new name is "cannot tell", with what is known.
    fn move_across(
        &self,
        call: &ActionCall,
        plan: &Moving<'_>,
        source: &mut Opened,
        mark: &Fingerprint,
        in_the_way: &InTheWay,
        watch: &CallWatch,
    ) -> Result<(), Halt> {
        let (file, from, into) = (plan.file, &plan.from, &plan.into);
        let working = new_working_name(&call.key);
        // Nothing was moved, and nothing will be until the whole file is
        // written there: that is what a note says from here on.
        self.note_writing(call, &working)
            .map_err(|halt| self.give_up(call, into, &working, halt))?;
        self.faults.reach(Point::RecordWriting)?;
        // A move is the same file somewhere else, on whichever disk that is.
        let to = Writing {
            into,
            name: working,
            may_run: MayRun::AsBefore,
        };
        let staged = self.stage(call, source, file, to, watch)?;
        let or_give_up = |halt: Halt| self.give_up(call, into, &staged.name, halt);
        let give_up = |why: String| or_give_up(Halt::Refused(why));
        if staged.mark != *mark {
            return Err(give_up(format!(
                "{} changed while Sovra was moving it, so Sovra left it in {}.",
                in_quotes(file),
                in_quotes(from.name())
            )));
        }
        self.note_started(call, Some(mark), Some(&staged.name))
            .map_err(or_give_up)?;
        if watch.stopped() {
            return Err(give_up(super::OUT_OF_TIME.to_owned()));
        }
        self.faults.reach(Point::BeforePublish)?;
        // Writing the file can take long, and what it would replace may have
        // been worked on meanwhile.
        if !in_the_way.is_still(into, file) {
            return Err(give_up(at_the_last_moment(file, into)));
        }
        // So may the file itself. It is still in one folder only, and stays
        // there as it is now.
        if !still_as_found(&from.dir, file, &source.found) {
            return Err(give_up(at_the_last_moment(file, from)));
        }
        // Only what was written here gets the name, whoever else uses this
        // folder. The original stays when it cannot.
        if !staged.is_called(&staged.name, into) {
            self.take_back_note(call);
            let file = in_quotes(file);
            return Err(staged.lost(
                into,
                &format!("left {file} in {}", in_quotes(from.name())),
                &format!("left both it and {file} where they are"),
            ));
        }
        let published = if plan.replace {
            place_over(&into.dir, &staged.name, &into.dir, file)
        } else {
            place_new(&into.dir, &staged.name, &into.dir, file, &self.faults)?
        };
        match published {
            Placed::Done => {}
            Placed::Both => self.clear_beside(into, Some(&staged.name)),
            Placed::NameTaken => {
                return Err(give_up(Self::name_taken(plan, &seen_now(into, file))));
            }
            Placed::OtherDisk => {
                return Err(give_up(Self::could_not_move(plan, io::ErrorKind::Other)));
            }
            Placed::Failed(kind) => return Err(give_up(Self::could_not_move(plan, kind))),
        }
        self.faults.reach(Point::Published)?;
        sync_folder(&into.dir);
        // The original goes only while what arrived is what was written: it
        // may be the only whole file there is.
        if !staged.is_called(file, into) {
            return Err(Halt::Unsure(format!(
                "{} It is still in {} too.",
                changed_meanwhile(file, into),
                in_quotes(from.name())
            )));
        }
        self.remove_source(plan, source)?;
        self.faults.reach(Point::SourceRemoved)?;
        Ok(())
    }

    // ---- files.make_folder -----------------------------------------------

    /// `files.make_folder`: a new folder inside a folder, or the one that is
    /// already there.
    pub(super) fn make_folder(
        &self,
        call: &ActionCall,
        given: &Given<'_>,
        watch: &CallWatch,
        started: bool,
    ) -> Result<Value, Halt> {
        let name = given.text("name")?;
        refuse_working_name(name)?;
        let parent = self.open_folder(given.text("folder")?)?;
        let place = parent.name();
        let location = parent.location_of(name);
        // The location is given back for a later step to be pointed at, so it
        // must be one Sovra would take.
        if let Err(why) = TextRule::FolderLocation.check(&location) {
            return Err(Halt::Refused(format!(
                "Sovra could not use a folder called {} in {}, because {why}.",
                in_quotes(name),
                in_quotes(place)
            )));
        }
        match look(&parent.dir, name).map_err(|_| cannot_look(&parent))? {
            Seen::Nothing => {}
            Seen::Folder => {
                // Already there. An earlier call with this key that got as
                // far as starting is taken to have made it.
                let result = made(started, &location);
                self.note_done(call, None, &result);
                return Ok(result);
            }
            Seen::File(_) => {
                return Err(Halt::Refused(format!(
                    "There is already a file called {} in {}, so a folder of \
                     that name cannot be made.",
                    in_quotes(name),
                    in_quotes(place)
                )));
            }
            Seen::Link => {
                return Err(Halt::Refused(format!(
                    "{} in {} is a link to somewhere else, and Sovra does not \
                     follow links.",
                    in_quotes(name),
                    in_quotes(place)
                )));
            }
            Seen::Other => {
                return Err(Halt::Refused(format!(
                    "There is already something called {} in {}, so a folder of \
                     that name cannot be made.",
                    in_quotes(name),
                    in_quotes(place)
                )));
            }
        }
        self.note_started(call, None, None)?;
        self.faults.reach(Point::RecordStarted)?;
        if !watch.begin_changes() {
            self.take_back_note(call);
            return Err(out_of_time());
        }
        self.faults.reach(Point::BeforeMakeFolder)?;
        let result = match parent.dir.create_dir(name) {
            Ok(()) => {
                self.faults.reach(Point::FolderMade)?;
                sync_folder(&parent.dir);
                made(true, &location)
            }
            // Someone made it in the same moment. It is there, which is all
            // this step is for.
            Err(error)
                if error.kind() == io::ErrorKind::AlreadyExists
                    && matches!(look(&parent.dir, name), Ok(Seen::Folder)) =>
            {
                made(false, &location)
            }
            Err(error) => {
                tracing::debug!(kind = ?error.kind(), "a workflow folder could not be made");
                self.take_back_note(call);
                return Err(Halt::Refused(match error.kind() {
                    io::ErrorKind::PermissionDenied => {
                        format!(
                            "Sovra is not allowed to make a folder in {}.",
                            in_quotes(place)
                        )
                    }
                    io::ErrorKind::AlreadyExists => taken(&seen_now(&parent, name), name, &parent),
                    _ => format!(
                        "Sovra could not make the folder {} in {}.",
                        in_quotes(name),
                        in_quotes(place)
                    ),
                }));
            }
        };
        self.note_done(call, None, &result);
        self.faults.reach(Point::RecordDone)?;
        Ok(result)
    }

    pub(super) fn make_folder_settled(&self, given: &Given<'_>) -> Result<Value, Halt> {
        let name = given.text("name")?;
        let parent = self.open_folder(given.text("folder")?)?;
        match look(&parent.dir, name) {
            Ok(Seen::Folder) => Ok(made(true, &parent.location_of(name))),
            // It may have been made and removed again since.
            Ok(Seen::Nothing) => Err(Halt::Unsure(format!(
                "There is no folder called {} in {} now.",
                in_quotes(name),
                in_quotes(parent.name())
            ))),
            Ok(Seen::File(_) | Seen::Link | Seen::Other) => Err(Halt::Unsure(format!(
                "What is called {} in {} is not a folder.",
                in_quotes(name),
                in_quotes(parent.name())
            ))),
            Err(_) => Err(cannot_look(&parent)),
        }
    }
}
