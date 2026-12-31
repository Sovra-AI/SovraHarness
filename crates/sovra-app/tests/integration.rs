//! Composition-root integration: real adapters wired the way the app wires them.
//!
//! Every file beside this one is a module of this single test binary. A separate
//! binary per file linked the whole dependency graph again for each one (80-220 MB
//! apiece), which dominated local test time and disk. Add a new test file as a
//! `mod` line here; `autotests = false` in Cargo.toml stops Cargo building it alone.

// Helpers several test files share. rustc loads a file as a module only once
// per crate, so they are declared here and imported with `use crate::<name>;`.
#[path = "../../../tests/support/model_http.rs"]
#[allow(
    clippy::unwrap_used,
    reason = "integration tests fail loudly by design; the helper kept this allowance as its own binary"
)]
mod http;
// How the app opens its database, so that the tests of a Sovra that is locked
// start one that is wired as the real one is.
#[path = "../src/memory.rs"]
mod memory;
// The app's own log, to see that nothing of a workflow is said in it.
#[path = "../src/logging.rs"]
mod logging;

mod code_workspace;
mod decision_records;
mod file_knowledge;
mod folder_meaning;
mod memory_lifecycle;
mod model_outlets;
mod one_copy;
mod performance_domains;
mod remote_control;
mod signals;
mod training_grid;
mod two_computers;
mod workflow_runs;
