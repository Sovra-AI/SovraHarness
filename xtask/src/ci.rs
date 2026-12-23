//! `cargo xtask ci`: the local gate.
//!
//! The everyday gate runs every lint and check but builds lean, so it fits on a shared,
//! nearly full disk: no incremental cache (one-off builds never reuse it), no debug info
//! for Sovra's own crates, and examples and benchmarks are not linked. Dependencies already
//! build without debug info, so their artifacts stay shared with `cargo xtask dev`.
//! `--full` is the complete gate: tests also link the examples, with the dev profile as is.

use std::path::Path;

use anyhow::bail;

use crate::{
    cargo_with_env, deps, docs, embedder, has_cargo_subcommand, plugin, release, step, styles,
    test_layout,
};

// Keep the cargo-test fallback in sync with the two explicit nextest profiles.
const ROOM: &str =
    "two_computers::two_computers_in_the_same_room_join_by_code_and_matching_pictures";
const CODE: &str = "tests::a_computer_showing_a_code_is_found_on_the_same_network";

/// This separate check deliberately fails on a network that blocks discovery.
pub(crate) fn nearby() -> anyhow::Result<()> {
    if !has_cargo_subcommand("nextest") {
        bail!("check-nearby needs cargo-nextest. Install it with cargo xtask setup.");
    }
    let mut failures = Vec::new();
    for (package, test) in [("sovra-mesh", CODE), ("sovra-app", ROOM)] {
        // Fail independently if a fixture is renamed or removed.
        if let Err(error) = cargo_with_env(
            &[
                "nextest",
                "run",
                "--profile",
                "nearby",
                "--workspace",
                "--tests",
                "--no-tests",
                "fail",
                "-E",
                &format!("package({package}) & test(={test})"),
            ],
            Gate::Lean.env(),
        ) {
            failures.push(format!("{test} failed ({error})"));
        }
    }
    if !failures.is_empty() {
        bail!("{}", failures.join("\n"));
    }
    Ok(())
}

/// Clippy never links, so both gates check every target: the lints are the same.
const CLIPPY: &[&str] = &[
    "clippy",
    "--workspace",
    "--all-targets",
    "--",
    "-D",
    "warnings",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gate {
    Lean,
    Full,
}

impl Gate {
    pub(crate) fn from_args(args: &[String]) -> anyhow::Result<Self> {
        match args {
            [] => Ok(Self::Lean),
            [flag] if flag == "--full" => Ok(Self::Full),
            _ => bail!("usage: cargo xtask ci [--full]"),
        }
    }

    /// Changes only how Sovra's own crates are built; the dependency profile already
    /// has `debug = false`, so dependency artifacts are reused, not rebuilt.
    fn env(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Lean => &[
                ("CARGO_INCREMENTAL", "0"),
                ("CARGO_PROFILE_DEV_DEBUG", "0"),
                ("CARGO_PROFILE_TEST_DEBUG", "0"),
            ],
            Self::Full => &[],
        }
    }

    /// `--tests` builds the library, binaries and integration tests, but not the examples,
    /// each of which links most of the app again.
    fn test_args(self, nextest: bool) -> &'static [&'static str] {
        match (self, nextest) {
            (Self::Lean, true) => &[
                "nextest",
                "run",
                "--profile",
                "ci",
                "--workspace",
                "--tests",
                "--no-tests",
                "pass",
            ],
            (Self::Full, true) => &[
                "nextest",
                "run",
                "--profile",
                "ci",
                "--workspace",
                "--no-tests",
                "pass",
            ],
            (Self::Lean, false) => &[
                "test",
                "--workspace",
                "--tests",
                "--",
                "--skip",
                ROOM,
                "--skip",
                CODE,
            ],
            (Self::Full, false) => &["test", "--workspace", "--", "--skip", ROOM, "--skip", CODE],
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Lean => "xtask ci",
            Self::Full => "xtask ci --full",
        }
    }
}

pub(crate) fn run(root: &Path, gate: Gate) -> anyhow::Result<()> {
    let before = disk::Usage::now(root);
    let env = gate.env();
    step("fmt", || cargo_with_env(&["fmt", "--all", "--check"], &[]))?;
    step("check-deps", || deps::check(root))?;
    step("check-tests", || test_layout::check(root))?;
    step("check-styles", || styles::check(root))?;
    step("check-docs", || docs::check(root))?;
    step("check-plugin", || plugin::check(root))?;
    step("check-release", || release::check(root))?;
    step("deny", || {
        cargo_with_env(&["deny", "--all-features", "check"], &[])
    })?;
    step("shear", || cargo_with_env(&["shear"], &[]))?;
    // With the model present the tests that compare it with its reference run too.
    embedder::fetch_or_warn(root);
    step("clippy", || cargo_with_env(CLIPPY, env))?;
    println!("Live multicast is separate: cargo xtask check-nearby on a multicast-capable LAN.");
    step("test", || {
        cargo_with_env(gate.test_args(has_cargo_subcommand("nextest")), env)
    })?;
    println!("\n{}: all gates passed", gate.name());
    println!("{}", disk::report(&before, &disk::Usage::now(root)));
    release::remind(root);
    Ok(())
}

/// How much `target/` grew during the run, so a run that outgrows the shared disk shows.
mod disk {
    use std::path::Path;

    pub(super) struct Usage {
        target_bytes: u64,
        free_bytes: Option<u64>,
    }

    impl Usage {
        pub(super) fn now(root: &Path) -> Self {
            // Shared target directories are how this Mac avoids building dependencies twice.
            let target = std::env::var_os("CARGO_TARGET_DIR")
                .map_or_else(|| root.join("target"), std::path::PathBuf::from);
            Self {
                target_bytes: size_of(&target),
                free_bytes: free(root),
            }
        }
    }

    fn size_of(path: &Path) -> u64 {
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return 0;
        };
        if !meta.is_dir() {
            return meta.len();
        }
        std::fs::read_dir(path).map_or(0, |entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| size_of(&entry.path()))
                .sum()
        })
    }

    /// Free space from `df -k`; `None` where it cannot be read (the report says so).
    fn free(root: &Path) -> Option<u64> {
        let out = std::process::Command::new("df")
            .arg("-k")
            .arg(root)
            .output()
            .ok()?;
        let kib: u64 = String::from_utf8_lossy(&out.stdout)
            .lines()
            .nth(1)?
            .split_whitespace()
            .nth(3)?
            .parse()
            .ok()?;
        Some(kib * 1024)
    }

    fn gb(bytes: u64) -> String {
        // Display only: tenths of a GB are well within f64's exact integer range.
        #[expect(clippy::cast_precision_loss, reason = "display rounding to 0.1 GB")]
        let gigabytes = bytes as f64 / f64::from(1u32 << 30);
        format!("{gigabytes:.1} GB")
    }

    pub(super) fn report(before: &Usage, after: &Usage) -> String {
        let free = after.free_bytes.map_or_else(
            || "free space unknown".to_owned(),
            |bytes| format!("{} free", gb(bytes)),
        );
        format!(
            "disk: target/ {} -> {} (+{}); {free}",
            gb(before.target_bytes),
            gb(after.target_bytes),
            gb(after.target_bytes.saturating_sub(before.target_bytes)),
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn report_says_growth_and_free_space() {
            let before = Usage {
                target_bytes: 1 << 30,
                free_bytes: Some(20 << 30),
            };
            let after = Usage {
                target_bytes: 7 << 30,
                free_bytes: None,
            };
            assert_eq!(
                report(&before, &after),
                "disk: target/ 1.0 GB -> 7.0 GB (+6.0 GB); free space unknown"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lean_gate_builds_without_incremental_or_debug_info_and_skips_examples() {
        let lean = Gate::Lean;
        assert_eq!(
            lean.env(),
            [
                ("CARGO_INCREMENTAL", "0"),
                ("CARGO_PROFILE_DEV_DEBUG", "0"),
                ("CARGO_PROFILE_TEST_DEBUG", "0"),
            ]
        );
        assert_eq!(
            lean.test_args(true),
            [
                "nextest",
                "run",
                "--profile",
                "ci",
                "--workspace",
                "--tests",
                "--no-tests",
                "pass"
            ]
        );
        assert_eq!(
            lean.test_args(false),
            [
                "test",
                "--workspace",
                "--tests",
                "--",
                "--skip",
                ROOM,
                "--skip",
                CODE
            ]
        );
    }

    #[test]
    fn full_gate_is_the_complete_build() {
        let full = Gate::Full;
        assert_eq!(full.env(), []);
        assert_eq!(
            full.test_args(true),
            [
                "nextest",
                "run",
                "--profile",
                "ci",
                "--workspace",
                "--no-tests",
                "pass"
            ]
        );
    }

    #[test]
    fn ci_takes_only_full() {
        assert_eq!(Gate::from_args(&[]).unwrap(), Gate::Lean);
        assert_eq!(Gate::from_args(&["--full".to_owned()]).unwrap(), Gate::Full);
        assert!(Gate::from_args(&["--fast".to_owned()]).is_err());
    }
}
