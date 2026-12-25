//! The folders a workflow may never be pointed at, and where a folder a
//! person picked really is.
//!
//! Sovra keeps its own files in folders of its own: saved work, chats, keys,
//! and the record this module keeps of what it started. A workflow that could
//! list, move or copy there could read what no step should, or undo the very
//! record that makes its steps safe to repeat. So a folder is refused when it
//! is one of those folders, lies inside one, or holds one.
//!
//! Which folder is which is judged by what the disk says each folder is, not
//! by the text of its location: a link, another spelling of the same name or
//! a second way to the same place does not get round it.

use std::path::{Path, PathBuf};

use sovra_core::workflows::in_quotes;

use super::folder::{Folder, Identity, NotOpened, open_folder};
use super::{Halt, LocalWorkflowFiles};

const SOVRAS_OWN: &str = "Sovra keeps its own files there, so a workflow cannot use that folder.";

/// Sovra's own folders.
#[derive(Debug)]
pub(super) struct SovrasOwn {
    folders: Vec<PathBuf>,
}

impl SovrasOwn {
    pub(super) const fn new(folders: Vec<PathBuf>) -> Self {
        Self { folders }
    }

    /// Whether the open folder at the end of `trail` is one of Sovra's own
    /// folders, lies inside one, or holds one.
    fn covers(&self, trail: &[Identity]) -> bool {
        let Some(folder) = trail.last() else {
            return false;
        };
        self.folders.iter().any(|own| {
            // One of Sovra's folders may not have been made yet. The nearest
            // folder above it that is there stands for it: a folder that
            // holds that one will hold Sovra's as soon as it is made.
            let Some((real, whole)) = nearest_real(own) else {
                return false;
            };
            // It is the folder, or inside it: the folder is on the way down.
            let is_or_inside = whole && Identity::at(&real).is_some_and(|own| trail.contains(&own));
            // It holds the folder: it is on the way down to Sovra's.
            let holds = || {
                real.ancestors()
                    .any(|above| Identity::at(above) == Some(*folder))
            };
            is_or_inside || holds()
        })
    }
}

/// The real place of `folder`, every link resolved, and whether `folder`
/// itself is there. When it is not, the real place of the nearest folder
/// above it that is.
fn nearest_real(folder: &Path) -> Option<(PathBuf, bool)> {
    folder
        .ancestors()
        .enumerate()
        .find_map(|(above, part)| Some((std::fs::canonicalize(part).ok()?, above == 0)))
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
    /// and never one of Sovra's own. Every file action reaches a folder
    /// through here and no other way.
    pub(super) fn open_folder(&self, location: &str) -> Result<Folder, Halt> {
        match open_folder(location) {
            Ok(folder) if self.own.covers(&folder.trail) => {
                Err(Halt::Refused(SOVRAS_OWN.to_owned()))
            }
            Ok(folder) => Ok(folder),
            Err(NotOpened::Refused(reason)) => Err(Halt::Refused(reason)),
            // Say where the folder really is, so the step can be pointed at
            // that. A link to one of Sovra's own folders is told that instead.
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
        if self.own.covers(&folder.trail) {
            return Err(SOVRAS_OWN.to_owned());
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
