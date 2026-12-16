//! Runtime behaviour driven through `Client`, asserted on `Event`s.
//!
//! Every file beside this one is a module of this single test binary. A separate
//! binary per file linked the whole dependency graph again for each one (80-220 MB
//! apiece), which dominated local test time and disk. Add a new test file as a
//! `mod` line here; `autotests = false` in Cargo.toml stops Cargo building it alone.

mod catalogue_refresh;
mod coding_route;
mod contact_sync;
mod file_index;
mod github;
mod google;
mod groups;
mod link_recovery;
mod mcp;
mod microsoft;
mod models;
mod plugins;
mod raspberry_pi;
mod schedules;
mod signup;
mod skills;
mod storage;
mod teams_artifacts;
mod voice;
