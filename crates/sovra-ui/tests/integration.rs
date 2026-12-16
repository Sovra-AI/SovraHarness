//! Headless GPUI tests: real views in a test window, runtime replaced by loopback.
//!
//! Every file beside this one is a module of this single test binary. A separate
//! binary per file linked the whole dependency graph again for each one (80-220 MB
//! apiece), which dominated local test time and disk. Add a new test file as a
//! `mod` line here; `autotests = false` in Cargo.toml stops Cargo building it alone.

mod connection_catalogue_ui;
mod connections;
mod development;
mod groups;
mod knowledge;
mod knowledge_files_surface;
mod mcp;
mod mcp_manage;
mod models;
mod native_surface;
mod people;
mod remote_control;
mod shell;
mod styling;
mod teams_artifacts;
