//! The desktop app's integration tests, linked once.
//!
//! Every file directly under `tests/` becomes its own executable containing the
//! whole application (about 500 MB each). As modules of one suite they link once.
//! Add a new test file here as a module. Test names start with the module, so
//! `cargo nextest run -p sovra-app -E 'test(/^two_computers::/)'` runs one file.

mod code_workspace;
mod decision_records;
mod file_knowledge;
mod folder_meaning;
mod memory_lifecycle;
#[allow(clippy::unwrap_used, reason = "integration fixtures fail loudly")]
#[path = "../../../../tests/support/model_http.rs"]
mod model_http;
mod model_outlets;
mod performance_domains;
mod remote_control;
mod training_grid;
mod two_computers;
