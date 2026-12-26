//! What is left in a person's folder when Sovra is ended while it writes a
//! file there.
//!
//! A file is written under a working name first. That name is made from the
//! call's key, and the note that the call is writing is on the disk before
//! the first byte is ([`Stage::Writing`]), so what is left is always known by
//! its exact name. It is cleared away when Sovra is asked how the call ended,
//! before the same call is made again, and whenever the run asks for it
//! (`clear_away`): the next try of a step may have another key, and would
//! never meet what this one left.
//!
//! Only that one name in that one folder is looked at, never every name of
//! its kind: two runs, or two computers, may be using the folder. And only an
//! ordinary file is removed. A link, a folder or anything else of that name is
//! not what Sovra wrote, so it stays and is named.

use std::io;

use sovra_core::workflows::{ActionCall, RepeatKey, in_quotes};

use super::faults::{Faults, Point};
use super::fingerprint::Fingerprint;
use super::folder::{Folder, Seen, look, name_of, sync_folder};
use super::record::Record;
use super::{Changing, Given, Halt, LocalWorkflowFiles, NEVER_STARTED, working_name};

impl Changing {
    /// The input that names the folder this action writes a file into. `None`
    /// for one that writes no file.
    const fn writes_into(self) -> Option<&'static str> {
        match self {
            Self::Copy | Self::Move => Some("into"),
            Self::MoveBack => Some("back_into"),
            Self::RemoveCopy | Self::MakeFolder => None,
        }
    }

    /// The input that names the folder that file comes from.
    const fn takes_from(self) -> &'static str {
        match self {
            Self::Copy | Self::Move => "from",
            Self::MoveBack => "out_of",
            Self::RemoveCopy | Self::MakeFolder => "folder",
        }
    }

    /// The input that names the file once it is there.
    const fn new_name(self) -> &'static str {
        match self {
            Self::Copy | Self::MakeFolder => "name",
            Self::Move | Self::MoveBack | Self::RemoveCopy => "file",
        }
    }
}

/// Clears away the file the call with `key` was writing in `into`. Says
/// whether there was one, or, in words for a person, why it is still there.
pub(super) fn clear(into: &Folder, key: &RepeatKey, faults: &Faults) -> Result<bool, String> {
    let name = working_name(key);
    let place = into.name();
    match look(&into.dir, &name) {
        Ok(Seen::Nothing) => return Ok(false),
        Ok(Seen::File(_)) => {}
        Ok(Seen::Folder | Seen::Link | Seen::Other) => {
            return Err(format!(
                "What is called {} in {} is not the file Sovra was writing, so Sovra left it \
                 there.",
                in_quotes(&name),
                in_quotes(place)
            ));
        }
        Err(_) => return Err(could_not_look(place, key)),
    }
    let removed = if faults.fails(Point::BeforeClear) {
        Err(io::ErrorKind::PermissionDenied)
    } else {
        into.dir.remove_file(&name).map_err(|error| error.kind())
    };
    match removed {
        Ok(()) => {
            sync_folder(&into.dir);
            Ok(true)
        }
        Err(io::ErrorKind::NotFound) => Ok(false),
        Err(kind) => {
            tracing::warn!(?kind, %key, "a part of a workflow file could not be cleared away");
            Err(format!(
                "Sovra could not remove the part it had written, {} in {}. You can delete that \
                 file.",
                in_quotes(&name),
                in_quotes(place)
            ))
        }
    }
}

fn could_not_look(place: &str, key: &RepeatKey) -> String {
    format!(
        "Sovra could not look in {} for the part it had written, {}.",
        in_quotes(place),
        in_quotes(&working_name(key))
    )
}

impl LocalWorkflowFiles {
    /// Clears away what `call` was writing when it was cut off, for a call
    /// that never gave the file its own name. Says whether there was
    /// anything, or why it is still there.
    ///
    /// `noted` is whether Sovra wrote down that it was writing. A Sovra before
    /// this one did that only when the whole file was written, so what is left
    /// is looked for without a note too.
    pub(super) fn clear_cut_off(
        &self,
        kind: Changing,
        call: &ActionCall,
        noted: bool,
    ) -> Result<bool, String> {
        let given = Given(&call.inputs);
        let Some(Ok(location)) = kind.writes_into().map(|input| given.text(input)) else {
            return Ok(false);
        };
        match self.open_folder(location) {
            Ok(into) => clear(&into, &call.key, &self.faults),
            // Without a note there is no more reason to think that something
            // is in a folder that cannot be opened than in any other.
            Err(_) if !noted => Ok(false),
            Err(_) => Err(could_not_look(name_of(location), &call.key)),
        }
    }

    /// Why `call` did not happen, for one that never gave a file its own
    /// name, once what it was writing is cleared away
    /// ([`Self::clear_cut_off`]).
    pub(super) fn cut_off(&self, kind: Changing, call: &ActionCall, noted: bool) -> String {
        let given = Given(&call.inputs);
        let stopped = match (
            given.text("file"),
            kind.writes_into().map(|input| given.text(input)),
        ) {
            (Ok(file), Some(Ok(location))) => format!(
                "Sovra was stopped while it was writing {} into {}.",
                in_quotes(file),
                in_quotes(name_of(location))
            ),
            (Ok(_) | Err(_), Some(Ok(_) | Err(_)) | None) => {
                "Sovra was stopped while it was carrying this step out.".to_owned()
            }
        };
        match self.clear_cut_off(kind, call, noted) {
            Ok(false) if !noted => NEVER_STARTED.to_owned(),
            Ok(_) => {
                self.take_back_note(call);
                format!("{stopped} Nothing of it is left there.")
            }
            Err(left) => format!("{stopped} {left}"),
        }
    }

    /// Clears away what `call` had written before it was cut off, for a call
    /// that had written all of it and may have given it its name. `None` when
    /// nothing is left, or the words that say what is.
    ///
    /// A person may have done something with the file since. What Sovra wrote
    /// goes only while the file is still in one of the folders the step names.
    pub(super) fn left_by(
        &self,
        kind: Changing,
        call: &ActionCall,
        started: &Record,
    ) -> Option<String> {
        let given = Given(&call.inputs);
        // A folder that cannot be opened is what the answer is already about.
        let into = self
            .open_folder(given.text(kind.writes_into()?).ok()?)
            .ok()?;
        let working = working_name(&call.key);
        if matches!(look(&into.dir, &working), Ok(Seen::Nothing)) {
            return None;
        }
        let size = started
            .fingerprint
            .as_deref()
            .and_then(Fingerprint::parse)
            .map(|mark| mark.size());
        let whole = |folder: &Folder, name: &str| matches!(look(&folder.dir, name), Ok(Seen::File(found)) if Some(found.len()) == size);
        let there = given
            .text(kind.new_name())
            .is_ok_and(|name| whole(&into, name));
        let here = || {
            let from = given
                .text(kind.takes_from())
                .and_then(|at| self.open_folder(at));
            matches!((from, given.text("file")), (Ok(from), Ok(file)) if whole(&from, file))
        };
        if there || here() {
            return clear(&into, &call.key, &self.faults).err();
        }
        Some(format!(
            "What Sovra had written is still in {}, as {}.",
            in_quotes(into.name()),
            in_quotes(&working)
        ))
    }

    /// Ends a call that changed nothing but its own working file: that is
    /// cleared away, and the note with it. One that cannot be is named, and
    /// the note then says that it is there.
    pub(super) fn give_up(&self, call: &ActionCall, into: &Folder, halt: Halt) -> Halt {
        let Halt::Refused(why) = halt else {
            return halt;
        };
        match clear(into, &call.key, &self.faults) {
            Ok(_) => {
                self.take_back_note(call);
                Halt::Refused(why)
            }
            Err(left) => {
                // One that cannot be written leaves the note before it, which
                // names the same file.
                let _ = self.note_writing(call);
                // Something was changed after all.
                let why = why
                    .strip_suffix(", and nothing was changed.")
                    .map_or(why.clone(), |start| format!("{start}."));
                Halt::Refused(format!("{why} {left}"))
            }
        }
    }
}
