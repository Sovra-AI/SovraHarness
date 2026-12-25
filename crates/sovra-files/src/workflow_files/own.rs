//! The folders a workflow may never be pointed at, and where a folder a
//! person picked really is.
//!
//! Sovra keeps its own files in folders of its own: saved work, chats, keys,
//! and the record this module keeps of what it started. A workflow that could
//! list, move or copy there could read what no step should, or undo the very
//! record that makes its steps safe to repeat. The folders that hold a
//! person's passwords, keys and sign-ins, and the ones whose programs start by
//! themselves, are no better a choice. Which those are, and what is said, is
//! in [`sovra_core::workflow_files::closed`]. A folder is refused when it is
//! one of them, lies inside one, or holds one.
//!
//! Which folder is which is judged by what the disk says each folder is: a
//! link, another spelling of the same name or a second way to the same place
//! does not get round it. The names on the way to where it really is are
//! looked at as well, which finds such folders in another home folder.

use std::path::{Path, PathBuf};

use sovra_core::terminal::HostOs;
use sovra_core::workflow_files::closed::{
    Closed, HOLDS_THE_HOME_FOLDER, ONLY_IN_A_HOME_FOLDER, THE_HOME_FOLDER, closed_by_name,
    closed_in_a_home_folder, closed_on_the_whole_computer,
};
use sovra_core::workflows::in_quotes;

use super::folder::{Folder, Identity, NotOpened, Seen, look, open_folder};
use super::{Halt, LocalWorkflowFiles};

/// The folders no workflow may be pointed at.
#[derive(Debug)]
pub(super) struct ClosedFolders {
    /// Sovra's own, made already or not.
    own: Vec<PathBuf>,
    /// The person's home folder, when it is known.
    home: Option<PathBuf>,
    /// The person's and the computer's, each with what it holds. Most
    /// computers have a few of them.
    others: Vec<(PathBuf, Closed)>,
}

impl ClosedFolders {
    pub(super) fn new(own: Vec<PathBuf>, home: Option<PathBuf>) -> Self {
        let os = HostOs::current();
        let mut others: Vec<(PathBuf, Closed)> = closed_on_the_whole_computer(os)
            .iter()
            .map(|place| (PathBuf::from(place), Closed::System))
            .collect();
        if let Some(home) = &home {
            others.extend(
                closed_in_a_home_folder(os).map(|(below, closed)| (home.join(below), closed)),
            );
        }
        Self { own, home, others }
    }

    /// Why `folder`, which is open, cannot be used by a workflow, or `None`
    /// when it can.
    fn why_closed(&self, folder: &Folder) -> Option<&'static str> {
        // What it is, or lies in, is said before what it holds.
        if self.own.iter().any(|own| is_or_is_in(folder, own)) {
            return Some(Closed::SovrasOwn.words());
        }
        let real = std::fs::canonicalize(&folder.location).ok();
        let kept_there = closed_by_name(&folder.location)
            .or_else(|| closed_by_name(real.as_deref()?.to_str()?))
            .or_else(|| {
                let (_, closed) = self
                    .others
                    .iter()
                    .find(|(place, _)| is_or_is_in(folder, place))?;
                Some(*closed)
            });
        if let Some(closed) = kept_there {
            return Some(closed.words());
        }
        if let Some(home) = self.home.as_deref().and_then(real_place_of) {
            if Identity::at(&home).as_ref() == folder.trail.last() {
                return Some(THE_HOME_FOLDER);
            }
            if holds(folder, &home) {
                return Some(HOLDS_THE_HOME_FOLDER);
            }
        }
        // One of Sovra's folders may not have been made yet. The nearest
        // folder above it that is there stands for it: a folder that holds
        // that one will hold Sovra's as soon as it is made.
        if self
            .own
            .iter()
            .filter_map(|own| nearest_real(own))
            .any(|real| holds(folder, &real))
        {
            return Some(Closed::SovrasOwn.words_for_what_holds_it());
        }
        // Of the others only what is there counts: nothing is said to be
        // kept in a folder that does not exist.
        self.others
            .iter()
            .find(|(place, _)| real_place_of(place).is_some_and(|real| holds(folder, &real)))
            .map(|(_, closed)| *closed)
            .or_else(|| {
                ONLY_IN_A_HOME_FOLDER
                    .into_iter()
                    .find(|(name, _)| matches!(look(&folder.dir, name), Ok(Seen::Folder)))
                    .map(|(_, closed)| closed)
            })
            .map(Closed::words_for_what_holds_it)
    }
}

/// Whether `folder` is the folder at `place` or lies inside it: that folder is
/// on the way down to it.
fn is_or_is_in(folder: &Folder, place: &Path) -> bool {
    real_place_of(place)
        .and_then(|real| Identity::at(&real))
        .is_some_and(|place| folder.trail.contains(&place))
}

/// Whether `folder` is the folder at `real`, a real location, or holds it: it
/// is on the way down to that one.
fn holds(folder: &Folder, real: &Path) -> bool {
    let Some(folder) = folder.trail.last() else {
        return false;
    };
    real.ancestors()
        .any(|above| Identity::at(above).as_ref() == Some(folder))
}

/// The real place of `folder`, every link resolved. `None` when it is not
/// there.
fn real_place_of(folder: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(folder).ok()
}

/// The real place of `folder`, or when it is not there the real place of the
/// nearest folder above it that is.
fn nearest_real(folder: &Path) -> Option<PathBuf> {
    folder.ancestors().find_map(real_place_of)
}

/// A real location as Sovra writes one. Windows hands back a form of its own
/// for a resolved location, which is not the form a person or a workflow
/// writes. Untested on Windows.
fn written(real: &Path) -> Option<String> {
    let text = real.to_str()?;
    Some(if cfg!(windows) {
        text.strip_prefix(r"\\?\").unwrap_or(text).to_owned()
    } else {
        text.to_owned()
    })
}

impl LocalWorkflowFiles {
    /// Opens the folder a step names: by its full location, through no link,
    /// and never a closed one. Every file action reaches a folder through
    /// here and no other way.
    pub(super) fn open_folder(&self, location: &str) -> Result<Folder, Halt> {
        match open_folder(location) {
            Ok(folder) => match self.closed.why_closed(&folder) {
                Some(reason) => Err(Halt::Refused(reason.to_owned())),
                None => Ok(folder),
            },
            Err(NotOpened::Refused(reason)) => Err(Halt::Refused(reason)),
            // Say where the folder really is, so the step can be pointed at
            // that. A link to a closed folder is told why it is closed.
            Err(NotOpened::ThroughLink) => Err(Halt::Refused(match self.real_place(location) {
                Ok(real) => format!(
                    "{} is reached through a shortcut. Its real place is {}: \
                     pick that folder for this step.",
                    in_quotes(location),
                    in_quotes(&real)
                ),
                Err(reason) => reason,
            })),
        }
    }

    /// Where the folder at `location` really is, with every link on the way
    /// resolved, when a workflow may be pointed at it.
    pub(super) fn real_place(&self, location: &str) -> Result<String, String> {
        let asked = Path::new(location);
        if !asked.is_absolute() {
            return Err(format!(
                "{} is not a folder's full location, so Sovra cannot tell which \
                 folder it is.",
                in_quotes(location)
            ));
        }
        let real = std::fs::canonicalize(asked).map_err(|error| {
            tracing::debug!(kind = ?error.kind(), "a picked folder could not be resolved");
            match error.kind() {
                std::io::ErrorKind::NotFound => {
                    format!("There is no folder at {}.", in_quotes(location))
                }
                std::io::ErrorKind::PermissionDenied => {
                    format!(
                        "Sovra is not allowed to open the folder at {}.",
                        in_quotes(location)
                    )
                }
                _ => format!(
                    "Sovra could not open the folder at {}.",
                    in_quotes(location)
                ),
            }
        })?;
        if !real.is_dir() {
            return Err(format!("{} is not a folder.", in_quotes(location)));
        }
        let Some(real) = written(&real) else {
            return Err(format!(
                "The folder at {} has a name Sovra cannot write down, so a workflow \
                 cannot use it.",
                in_quotes(location)
            ));
        };
        // What a step can open at run time is what may be stored for it. The
        // real place has no link in it, so this cannot come back here.
        let folder = match open_folder(&real) {
            Ok(folder) => folder,
            Err(NotOpened::Refused(reason)) => return Err(reason),
            Err(NotOpened::ThroughLink) => {
                return Err(format!(
                    "The folder at {} was moved while Sovra was looking for it. Pick \
                     it again.",
                    in_quotes(location)
                ));
            }
        };
        if let Some(reason) = self.closed.why_closed(&folder) {
            return Err(reason.to_owned());
        }
        if folder.dir.entries().is_err() {
            return Err(format!(
                "Sovra is not allowed to look in the folder at {}.",
                in_quotes(&real)
            ));
        }
        Ok(real)
    }
}
