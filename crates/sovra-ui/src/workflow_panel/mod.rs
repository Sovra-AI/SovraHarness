//! The Workflow panel: a workflow shown beside the chat.
//!
//! - `board`: the workflow as a column of cards joined by a line, where it is
//!   read, changed and watched ([`BoardView`]). It reports what the person did
//!   and never changes a workflow.
//! - `step_editor`: what is open on the board: the fields of one card, or the
//!   list a new step is chosen from ([`StepEditor`]). It reports checked edits
//!   and asks the pane for the folder window.
//! - `pane`: the pane beside the chat that owns both. It reads the open workflow
//!   from the desk's state, sends what the person does as desk commands, and
//!   holds the header, what is said around the board, and the sheets.
//! - `look`: the tile, the colour and the sign of each kind of step and of each
//!   state, for the board, the list of workflows and the chat.
//! - `step_words`: what the editor knows about a step: how a length of time is
//!   typed, what a step may use, a new step.
//! - `new_step`: the step each kind starts as when it is added.
//! - `builds`: which builds of Sovra's helper the pane shows, and in which
//!   chat.
//! - `fixes`: which part of the pane puts a finding of the checker right.
//! - `questions`: a question a run waits on, in the chat and, where the pane
//!   covers the chat, in the pane.
//! - `run_step`: when a step of a run ran, what it was given and what a test run
//!   would do.
//! - `access`: **What may workflows do here?** about one connected app, for this panel
//!   and the Connections page.
//! - `apps`: everything a workflow can use, Sovra's own and what the connected apps
//!   can do, as one list for the whole window.
//! - `used_by`: which workflows use a connected app, and what is said before it is
//!   paused or removed.
//! - `rows`: what one workflow says in the list on the Workflows page.
//! - `words` and `parts`: the plain words and the small pieces the pane and
//!   the Workflows page share.

mod about;
pub(crate) mod access;
pub(crate) mod apps;
pub mod board;
pub(crate) mod builds;
mod fixes;
pub(crate) mod look;
mod new_step;
pub(crate) mod pane;
pub(crate) mod parts;
pub(crate) mod questions;
#[cfg(test)]
pub(crate) mod redraws;
pub(crate) mod rows;
mod run_step;
pub mod step_editor;
mod step_words;
pub(crate) mod used_by;
pub(crate) mod words;

pub(crate) use about::{WentBack, about_strip};
pub use apps::WorkflowApps;
pub use board::{BoardEvent, BoardView, Changes, Fresh, RunOnBoard};

/// Where the person who is pressing something is: at this computer, or at the
/// paired phone whose press this is, by the name they gave it.
pub(crate) fn person_at(
    workspace: &sovra_core::WorkspaceState,
    cx: &gpui_kit::App,
) -> sovra_core::workflow_desk::PersonAt {
    use sovra_core::workflow_desk::PersonAt;
    if !crate::remote_control_view::is_remote_input(cx) {
        return PersonAt::ThisComputer;
    }
    let remote = &workspace.remote_control;
    let named = remote.connected_phone.and_then(|phone| {
        remote
            .phones
            .iter()
            .find(|paired| paired.device == phone)
            .map(|paired| paired.name.clone())
    });
    PersonAt::Phone {
        device: named.unwrap_or_else(|| "A paired phone".to_owned()),
    }
}
pub(crate) use new_step::what_makes;
pub use step_editor::{EditorSubject, FolderWindow, StepEditor, StepEditorEvent, Unfinished};
