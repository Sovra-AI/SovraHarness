//! Runtime behaviour driven through `Client`, asserted on `Event`s.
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
#[path = "../../../tests/support/stand_in_app.rs"]
#[allow(
    dead_code,
    clippy::unwrap_used,
    reason = "shared with the example that serves it, and integration tests fail loudly by design"
)]
mod stand_in_app;

mod catalogue_refresh;
mod coding_route;
mod connected_apps;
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
mod project_knowledge;
mod raspberry_pi;
mod schedules;
mod signup;
mod skills;
mod storage;
mod teams_artifacts;
mod vault_and_auth_security;
mod voice;
mod workflow_apps_in_chat;
mod workflow_as_typed;
mod workflow_chat_tools;
mod workflow_desk;
mod workflow_desk_timings;
mod workflow_live;
mod workflow_phone;
mod workflow_plan_card;
mod workflow_replies;
mod workflow_runs;
mod workflow_shortcuts;
mod workflow_turn_tools;
mod workflows;
