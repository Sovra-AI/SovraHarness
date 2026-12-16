//! Code agent conformance and regression suites for the pure domain.
//!
//! Every file beside this one is a module of this single test binary. A separate
//! binary per file linked the whole dependency graph again for each one (80-220 MB
//! apiece), which dominated local test time and disk. Add a new test file as a
//! `mod` line here; `autotests = false` in Cargo.toml stops Cargo building it alone.

mod opencode_conformance;
mod opencode_regressions;
