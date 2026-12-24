//! The Workflow panel: a workflow shown beside the chat.
//!
//! - `flow_canvas`: the picture of a workflow ([`FlowCanvas`]). It is given a
//!   scene and reports what the person did; it never changes a workflow.
//! - `pane`: the pane beside the chat that owns the picture. It reads the open
//!   workflow from the desk's state, sends what the person does as desk
//!   commands, and holds the header, the bands, the sheets and the workflow
//!   read as steps.
//! - `new_step`: the step each kind starts as when it is added from the picture.
//! - `words` and `parts`: the plain words and the small pieces the pane and
//!   the Workflows page share.

pub mod flow_canvas;
mod new_step;
pub(crate) mod pane;
pub(crate) mod parts;
pub mod step_editor;
mod step_words;
pub mod steps_list;
pub(crate) mod words;

pub use flow_canvas::{FlowCanvas, FlowCanvasEvent, StepState};
pub use step_editor::{EditorSubject, StepEditor, StepEditorEvent};
pub use steps_list::{StepsList, StepsListEvent};
