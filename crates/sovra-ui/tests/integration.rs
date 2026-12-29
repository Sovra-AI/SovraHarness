//! Headless GPUI tests: real views in a test window, runtime replaced by loopback.
//!
//! Every file beside this one is a module of this single test binary. A separate
//! binary per file linked the whole dependency graph again for each one (80-220 MB
//! apiece), which dominated local test time and disk. Add a new test file as a
//! `mod` line here; `autotests = false` in Cargo.toml stops Cargo building it alone.

// Helpers several test files share. rustc loads a file as a module only once
// per crate, so they are declared here and imported with `use crate::<name>;`.
#[path = "support/composer.rs"]
mod composer_options;
#[path = "support/knowledge.rs"]
mod knowledge_support;
#[path = "support/nav.rs"]
mod nav;

mod chrome_plugin;
mod connection_catalogue_ui;
mod connections;
mod development;
mod groups;
mod knowledge;
mod knowledge_files_surface;
mod knowledge_patterns;
mod login_and_encryption;
mod mcp;
mod mcp_manage;
mod models;
mod native_surface;
mod people;
mod projects;
mod remote_control;
mod shell;
mod silent_copy;
mod styling;
mod teams_artifacts;
mod window_host;
mod window_life;
mod workflow_artifact;
