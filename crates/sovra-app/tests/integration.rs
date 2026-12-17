//! Composition-root integration: real adapters wired the way the app wires them.
//!
//! Every file beside this one is a module of this single test binary. A separate
//! binary per file linked the whole dependency graph again for each one (80-220 MB
//! apiece), which dominated local test time and disk. Add a new test file as a
//! `mod` line here; `autotests = false` in Cargo.toml stops Cargo building it alone.

// Helpers several test files share. rustc loads a file as a module only once
// per crate, so they are declared here and imported with `use crate::<name>;`.
#[expect(
    clippy::unwrap_used,
    reason = "the loopback fixture fails loudly, like the tests using it"
)]
#[path = "../../../tests/support/model_http.rs"]
mod http;

mod code_workspace;
mod decision_records;
mod file_knowledge;
mod folder_meaning;
mod memory_lifecycle;
mod model_outlets;
mod performance_domains;
mod remote_control;
mod training_grid;
mod two_computers;
