//! The Workflow panel: a workflow shown beside the chat.
//!
//! - `flow_canvas`: the picture of a workflow ([`FlowCanvas`]). It is given a
//!   scene and reports what the person did; it never changes a workflow. The
//!   one table of icons for each kind of step and each mark is its own.
//! - `steps_list`: the same workflow as numbered sentences ([`StepsList`]),
//!   which can do by keyboard everything the picture can. It reports what the
//!   person did and changes nothing either.
//! - `step_editor`: where one step, what starts the workflow, or its limits
//!   are filled in, and where a new step is chosen ([`StepEditor`]). It
//!   reports checked edits and asks the pane for the folder window.
//! - `pane`: the pane beside the chat that owns all three. It reads the open
//!   workflow from the desk's state, sends what the person does as desk
//!   commands, and holds the header, the bands, the tabs and the sheets.
//! - `step_words`: what the list and the editor both know about a step: what
//!   an earlier step gives back, how a length of time is typed, a new step.
//! - `new_step`: the step each kind starts as when it is added.
//! - `builds`: which builds of Sovra's helper the pane shows, and in which
//!   chat.
//! - `fixes`: which part of the pane puts a finding of the checker right.
//! - `questions`: the card of a question a run waits on, in the pane and in
//!   the workflow's own chat.
//! - `run_step`: one step of a run or a try, as the list and the card beside
//!   the picture both show it.
//! - `access`: **What may workflows do here?** about one connected app, for this panel
//!   and the Connections page.
//! - `apps`: everything a workflow can use, Sovra's own and what the connected apps
//!   can do, as one list for the whole window.
//! - `used_by`: which workflows use a connected app, and what is said before it is
//!   paused or removed.
//! - `words` and `parts`: the plain words and the small pieces the pane and
//!   the Workflows page share.

mod about;
pub(crate) mod access;
pub(crate) mod apps;
pub mod board;
pub(crate) mod builds;
mod fixes;
pub mod flow_canvas;
pub(crate) mod look;
mod new_step;
pub(crate) mod pane;
pub(crate) mod parts;
pub(crate) mod questions;
#[cfg(test)]
pub(crate) mod redraws;
mod run_step;
pub mod step_editor;
mod step_words;
pub mod steps_list;
pub(crate) mod used_by;
pub(crate) mod words;

pub(crate) use about::about_strip;
pub use apps::WorkflowApps;
pub use board::{BoardEvent, BoardView, Changes, Fresh, RunOnBoard};
pub use flow_canvas::{FlowCanvas, FlowCanvasEvent, StepState};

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
pub use step_editor::{
    EditorHeight, EditorSubject, FolderWindow, StepEditor, StepEditorEvent, Unfinished,
};
pub use steps_list::{RunSteps, StepsList, StepsListEvent};
