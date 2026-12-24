//! The Workflow panel: a workflow shown beside the chat.
//!
//! So far this holds one part, the picture of a workflow ([`FlowCanvas`]).
//! It is on no page yet. The page that will own it gives it a scene and
//! listens for what the person did.

pub mod flow_canvas;
pub mod step_editor;
mod step_words;
pub mod steps_list;

pub use flow_canvas::{FlowCanvas, FlowCanvasEvent, StepState};
pub use step_editor::{EditorSubject, StepEditor, StepEditorEvent};
pub use steps_list::{StepsList, StepsListEvent};
