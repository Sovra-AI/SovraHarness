//! The places inside a file action where a test can stop it, as a crash
//! would, or change the folder underneath it.
//!
//! A real build never sets any of this, so every question here is answered
//! "no" and the action runs straight through. Only the tests in this crate
//! can set a plan.

use std::sync::{Mutex, PoisonError};

use super::Halt;

/// One place a file action passes on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Point {
    /// A file has been looked at and is about to be opened.
    BeforeOpen,
    /// Sovra has written down that it is about to write a working file.
    RecordWriting,
    /// The working file exists and is empty.
    TempCreated,
    /// Part of the content is in the working file.
    TempPartWritten,
    /// All of the content is in the working file, which is about to be given
    /// the permissions the file is to have.
    BeforePermissions,
    /// All of the content is in the working file and on the disk.
    TempSynced,
    /// Sovra has written down what it is about to do.
    RecordStarted,
    /// The working file is about to be given the file's own name.
    BeforePublish,
    /// The working file has the file's own name.
    Published,
    /// On a disk that cannot rename without replacing: the file has its new
    /// name and still has its old one.
    HasBothNames,
    /// A file is about to be moved to its new folder in one step.
    BeforePlace,
    /// The file is in its new folder.
    Placed,
    /// A copied file is about to be taken out of the folder it came from.
    BeforeRemoveSource,
    /// The file is no longer in the folder it came from.
    SourceRemoved,
    /// A file that was checked is about to be removed.
    BeforeRemove,
    /// The file has been removed.
    Removed,
    /// A folder is about to be made.
    BeforeMakeFolder,
    /// The folder has been made.
    FolderMade,
    /// A working file is about to be cleared away.
    BeforeClear,
    /// Sovra has written down that it finished.
    RecordDone,
}

type Hook = Box<dyn FnMut(Point) + Send>;

#[derive(Default)]
struct Plan {
    /// Stop here with nothing tidied up, as a crash would.
    crash_at: Option<Point>,
    /// The step that follows this point fails as a disk would fail it.
    fail_at: Option<Point>,
    /// Run this at every point, to change the folder under the action.
    hook: Option<Hook>,
    /// Treat the two folders of a move as being on different disks.
    other_disk: bool,
    /// Treat this disk as one that cannot rename without replacing.
    link_only: bool,
}

/// What a test has asked to go wrong. Empty outside tests.
#[derive(Default)]
pub(super) struct Faults {
    plan: Mutex<Plan>,
}

impl std::fmt::Debug for Faults {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Faults").finish_non_exhaustive()
    }
}

impl Faults {
    fn plan(&self) -> std::sync::MutexGuard<'_, Plan> {
        self.plan.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Passes `point`. An action stops here, with nothing tidied up, when a
    /// test asked for a crash at this point.
    pub(super) fn reach(&self, point: Point) -> Result<(), Halt> {
        // The hook is taken out while it runs, so it may call back in here.
        let hook = self.plan().hook.take();
        if let Some(mut hook) = hook {
            hook(point);
            self.plan().hook.get_or_insert(hook);
        }
        if self.plan().crash_at == Some(point) {
            return Err(Halt::Crashed);
        }
        Ok(())
    }

    /// Whether the step that follows `point` is to fail.
    pub(super) fn fails(&self, point: Point) -> bool {
        self.plan().fail_at == Some(point)
    }

    pub(super) fn other_disk(&self) -> bool {
        self.plan().other_disk
    }

    pub(super) fn link_only(&self) -> bool {
        self.plan().link_only
    }
}

#[cfg(test)]
impl Faults {
    pub(super) fn crash_at(&self, point: Point) {
        self.plan().crash_at = Some(point);
    }

    pub(super) fn fail_at(&self, point: Point) {
        self.plan().fail_at = Some(point);
    }

    pub(super) fn on_reach(&self, hook: impl FnMut(Point) + Send + 'static) {
        self.plan().hook = Some(Box::new(hook));
    }

    pub(super) fn pretend_other_disk(&self) {
        self.plan().other_disk = true;
    }

    pub(super) fn pretend_link_only(&self) {
        self.plan().link_only = true;
    }

    pub(super) fn clear(&self) {
        *self.plan() = Plan::default();
    }
}
