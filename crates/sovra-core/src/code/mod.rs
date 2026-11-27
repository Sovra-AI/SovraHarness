//! The developer Code tab: permission modes and rules, path confinement, checkpoints
//! and session state. Pure rules only; the runtime does the file, process and git IO,
//! and the UI renders. Unlike the rest of Sovra, the Code tab is for developers, so its
//! copy may use developer terms (diff, commit, worktree, sandbox).

mod checkpoints;
mod glob;
mod mode;
mod path;
mod permissions;

pub use checkpoints::{Before, Checkpoint, CheckpointLog};
pub use glob::PathPattern;
pub use mode::PermissionMode;
pub use path::{ProjectPath, resolve};
pub use permissions::{
    AskReason, CheckContext, Decision, DenyReason, PermissionRule, RuleEffect, RuleTarget,
    ToolAction, decide,
};
