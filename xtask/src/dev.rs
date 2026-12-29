//! Manual native development launch. One build + run per `cargo xtask dev`;
//! there is no file watcher or auto-reload — re-run `dev` yourself to pick up edits.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, bail};

use crate::running_copy::{Copy, Slot};

/// Default warning threshold for the whole target directory. A cold debug build plus the
/// hook's clippy/test artefacts is ~15 GiB; an unpruned long-lived target once reached 85 GiB.
pub(crate) const DEFAULT_BUDGET_GIB: u64 = 30;
pub(crate) const BUDGET_ENV: &str = "SOVRA_TARGET_BUDGET_GIB";
pub(crate) const GIB: u64 = 1024 * 1024 * 1024;

/// Exclusive OS lock held by `cargo xtask dev` while that one-shot session runs.
#[derive(Debug)]
pub(crate) struct WatchLock {
    _file: File,
}

impl WatchLock {
    /// Lock file under the effective Cargo target directory (`…/dev/watch.lock`).
    pub(crate) fn path(root: &Path) -> PathBuf {
        watch_state_dir(root).join("watch.lock")
    }
}

/// `target/dev` (or `$CARGO_TARGET_DIR/dev`), where the one-shot dev session keeps its lock.
pub(crate) fn watch_state_dir(root: &Path) -> PathBuf {
    // Fall back to `<root>/target` when metadata is unavailable (unit-test roots).
    target_dir(root)
        .unwrap_or_else(|_| root.join("target"))
        .join("dev")
}

/// Acquire both development slots for cache maintenance, or fail if either is in use.
/// Callers that reclaim `target/` must hold this across the clean.
pub(crate) fn try_watch_lock(root: &Path) -> anyhow::Result<(WatchLock, WatchLock)> {
    let first = acquire_lock(&WatchLock::path(root))?;
    let second = acquire_lock(&watch_state_dir(root).join("second/watch.lock"))?;
    Ok((first, second))
}

fn acquire_lock(lock_path: &Path) -> anyhow::Result<WatchLock> {
    try_lock(lock_path)?
        .with_context(|| format!("a live development session holds {}", lock_path.display()))
}

/// `None` while another session holds it.
fn try_lock(lock_path: &Path) -> anyhow::Result<Option<WatchLock>> {
    let state = lock_path
        .parent()
        .context("watch.lock path missing parent directory")?;
    std::fs::create_dir_all(state).context("create dev runner state directory")?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)
        .context("open dev runner lock")?;
    match file.try_lock() {
        Ok(()) => Ok(Some(WatchLock { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error).context("lock dev runner lock"),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Options {
    /// The second window, with its own data.
    pub(crate) second: bool,
    /// Stop the earlier build, agents included, and start the new one.
    pub(crate) replace: bool,
}

impl Options {
    pub(crate) fn parse(arguments: &[String]) -> anyhow::Result<Self> {
        let mut options = Self::default();
        for argument in arguments {
            let flag = match argument.as_str() {
                "--second" => &mut options.second,
                "--replace" => &mut options.replace,
                _ => bail!("usage: cargo xtask dev [--second] [--replace]"),
            };
            if std::mem::replace(flag, true) {
                bail!("usage: cargo xtask dev [--second] [--replace]");
            }
        }
        Ok(options)
    }

    /// The same command again, with `--replace`.
    fn replace_command(self) -> &'static str {
        if self.second {
            "cargo xtask dev --second --replace"
        } else {
            "cargo xtask dev --replace"
        }
    }
}

/// What `dev` does about a copy that is running already.
#[derive(Debug, PartialEq, Eq)]
enum Plan {
    /// Nobody is in the way: build and launch.
    Launch,
    /// Show the earlier build and say that it is the earlier one.
    Show {
        line: String,
    },
    /// Build first, then stop the earlier build: a compile error must not cost the
    /// agents that work in it.
    Replace,
    /// Another build is in the way: show its window, which may be closed, and stop.
    Foreign {
        program: PathBuf,
    },
    Refuse(String),
}

fn plan(copy: Copy, slot_is_free: bool, options: Options) -> Plan {
    match copy {
        Copy::Earlier { .. } if options.replace => Plan::Replace,
        Copy::Earlier { line } => Plan::Show { line },
        // The new copy waits for it by itself.
        Copy::Closing => Plan::Launch,
        // Never stop a Sovra this command did not build: it may be the one the
        // person works in.
        Copy::Other { program } => Plan::Foreign { program },
        Copy::Silent => Plan::Refuse(
            "Sovra is running but does not answer. Try again in a moment. If it stays that way, \
             end that process yourself."
                .to_owned(),
        ),
        Copy::Unknown if slot_is_free => Plan::Launch,
        Copy::Unknown if options.second => Plan::Refuse(
            "The second dev slot is busy: it is still building, or its window is open. Wait for \
             the build or close that window before retrying."
                .to_owned(),
        ),
        Copy::Unknown => Plan::Refuse(
            "The main dev slot is busy: it is still building, or its window is open. Wait for \
             the build, close that window, or try `just dev --second`."
                .to_owned(),
        ),
    }
}

/// How to get past a Sovra that this slot did not build.
fn foreign(program: &Path, shown: bool) -> String {
    let name = program.display();
    let way_out = if shown {
        "Its window is open now: quit it there (Settings, When you close Sovra)".to_owned()
    } else {
        format!(
            "Its window could not be shown. `'{name}' --show` tries again, and \
             `'{name}' --stop-agents` lists what is running in it, asks, and quits it"
        )
    };
    format!(
        "Another Sovra ({name}) is using the same data. {way_out}. Or run \
         `cargo xtask dev --second` for a window with its own data."
    )
}

/// Waits for the session that started the earlier build to notice that it ended.
fn lock_after_stop(lock_path: &Path) -> anyhow::Result<WatchLock> {
    let (_held, never) = std::sync::mpsc::channel::<()>();
    for _ in 0..600 {
        if let Some(lock) = try_lock(lock_path)? {
            return Ok(lock);
        }
        let _ = never.recv_timeout(std::time::Duration::from_millis(100));
    }
    acquire_lock(lock_path).context("Sovra stopped, but the session that started it did not end")
}

/// One-shot: report disk usage, then build and launch the app with `SOVRA_DEV=1`.
/// No file watching — re-run `cargo xtask dev` to reload after edits.
pub(crate) fn run(root: &Path, options: Options) -> anyhow::Result<()> {
    let second = options.second;
    #[cfg(target_os = "linux")]
    anyhow::ensure!(
        std::env::var_os("DISPLAY").is_some_and(|value| !value.is_empty())
            || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty()),
        "No Linux desktop display is configured. Open a terminal or start a new tmux session \
         from your desktop, then rerun `just dev`. For a build without a window, run `just build-linux --debug`."
    );
    let target = target_dir(root)?;
    let mut state = target.join("dev");
    if second {
        state.push("second");
    }
    let lock_path = state.join("watch.lock");
    let lock = try_lock(&lock_path)?;
    let slot = Slot {
        state: &state,
        program: staged_program(&state, second),
        second,
    };
    // Asked even when the slot is free: the terminal that started the earlier build
    // may be gone while Sovra goes on.
    let mut replace = false;
    match plan(slot.copy()?, lock.is_some(), options) {
        Plan::Launch => {}
        Plan::Replace => replace = true,
        Plan::Show { line } => {
            slot.show()?;
            println!("{line} Its window is open now.");
            println!("This is the earlier build; your new code is not in it.");
            println!(
                "To stop it, agents included, and start the new build: `{}`",
                options.replace_command()
            );
            return Ok(());
        }
        Plan::Foreign { program } => {
            let shown = slot.show().is_ok();
            bail!(foreign(&program, shown));
        }
        Plan::Refuse(reason) => bail!(reason),
    }

    println!("Sovra dev: one-shot build and launch (no auto-reload).");
    let flag = if second { " --second" } else { "" };
    println!("Re-run `cargo xtask dev{flag}` after edits to pick up changes.");
    println!(
        "Target directory warning threshold: {} GiB (override with {BUDGET_ENV}).",
        budget_gib()
    );

    report_budget(&target, budget_bytes());
    crate::embedder::fetch_or_warn(root);
    let binary = crate::build_app::executable(root, false)?;
    if replace {
        println!("The new build is ready. Stopping the earlier one.");
        slot.stop()?;
    }
    let lock = match lock {
        Some(lock) => lock,
        None => lock_after_stop(&lock_path)?,
    };

    #[cfg(target_os = "macos")]
    let result = crate::macos_dev::run(root, &binary, &slot);
    #[cfg(not(target_os = "macos"))]
    let result = launch_direct(root, &binary, &slot);
    drop(lock); // Held for this session; the OS releases it even after a crash.
    result
}

/// Where this slot keeps the program it runs.
fn staged_program(state: &Path, second: bool) -> PathBuf {
    #[cfg(target_os = "macos")]
    return crate::macos_dev::program(state, second);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = second;
        state.join(format!("sovra{}", std::env::consts::EXE_SUFFIX))
    }
}

#[cfg(not(target_os = "macos"))]
fn launch_direct(root: &Path, executable: &Path, slot: &Slot<'_>) -> anyhow::Result<()> {
    // A running Windows executable cannot be replaced by the other slot's rebuild.
    let (state, binary, second) = (slot.state, &slot.program, slot.second);
    // An open Chrome window starts this file for a moment to look for Sovra. A
    // running file cannot be written, but another can take its place.
    let staged = binary.with_extension("new");
    std::fs::copy(executable, &staged)
        .and_then(|_| std::fs::rename(&staged, binary))
        .with_context(|| format!("stage the development executable at {}", binary.display()))?;
    slot.staged()?;
    crate::auth_plugin::stage(root, state)
        .context("Sovra built successfully but could not prepare the development sign-in plugin")?;
    let mut command = Command::new(binary);
    command.current_dir(root);
    configure_launch(&mut command, root, second);
    println!(
        "Launching Sovra Development from {}",
        command.get_program().to_string_lossy()
    );
    crate::run(&mut command).context("Sovra built successfully but the development app exited with an error. See the app output above.")
}

pub(crate) fn configure_launch(command: &mut Command, root: &Path, second: bool) {
    command.env("SOVRA_SECOND_DEVELOPMENT", if second { "1" } else { "0" });
    // Use the development credential store so rebuilds never trigger a keychain prompt.
    command.env("SOVRA_DEV", "1");
    if let Some(file) = primary_google_client_file(root) {
        command.env("SOVRA_DEV_GOOGLE_CLIENT_FILE", file);
    }
    if std::env::var_os("RUST_BACKTRACE").is_none() {
        command.env("RUST_BACKTRACE", "1");
    }
}

/// Git lists the primary checkout first. Pass only its config path to the app
/// so linking the worktree copies neither settings nor secrets.
fn primary_google_client_file(root: &Path) -> Option<PathBuf> {
    let output = Command::new("git")
        .args(["worktree", "list", "--porcelain", "-z"])
        .current_dir(root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let path = parse_primary_worktree_path(&output.stdout)?;
    let file = Path::new(path).join("google-client.env");
    file.is_file().then_some(file)
}

fn parse_primary_worktree_path(porcelain_z: &[u8]) -> Option<&str> {
    let first = porcelain_z.split(|&byte| byte == 0).next()?;
    std::str::from_utf8(first.strip_prefix(b"worktree ")?).ok()
}

pub(crate) fn budget_gib() -> u64 {
    std::env::var_os(BUDGET_ENV)
        .and_then(|value| value.to_str()?.trim().parse().ok())
        .filter(|&gib| gib > 0)
        .unwrap_or(DEFAULT_BUDGET_GIB)
}

pub(crate) fn budget_bytes() -> u64 {
    budget_gib().saturating_mul(GIB)
}

/// Stale dependency variants (lockfile bumps, feature or flag changes) pile up in
/// `target/debug/deps` forever; Cargo has no stable target-directory GC. A build
/// lock does not protect binaries already running or about to be launched by
/// nextest, so a live `cargo xtask dev` session must never clean the shared target.
fn report_budget(target: &Path, budget: u64) {
    let used = dir_size(target);
    if used <= budget {
        return;
    }
    println!(
        "Sovra dev: target directory is {:.1} GiB (warning threshold {} GiB).",
        gib(used),
        budget / GIB
    );
    println!(
        "Build outputs were kept because this session and other Cargo commands may need them. \
         To reclaim space when idle, stop `cargo xtask dev` and run \
         `just clear-cache`."
    );
}

/// The effective target directory, honouring `CARGO_TARGET_DIR` and Cargo config.
pub(crate) fn target_dir(root: &Path) -> anyhow::Result<PathBuf> {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version=1", "--no-deps", "--offline"])
        .current_dir(root)
        .output()
        .context("run cargo metadata")?;
    if !output.status.success() {
        bail!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).context("parse cargo metadata")?;
    metadata["target_directory"]
        .as_str()
        .map(PathBuf::from)
        .context("cargo metadata has no target_directory")
}

/// Apparent size of every file below `path`, without following symlinks.
pub(crate) fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => dir_size(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |meta| meta.len()),
            _ => 0,
        })
        .sum()
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a one-decimal human-readable size"
)]
pub(crate) fn gib(bytes: u64) -> f64 {
    bytes as f64 / GIB as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dir_size_sums_nested_files() {
        let dir = std::env::temp_dir().join(format!("sovra-xtask-size-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("deps/nested")).unwrap();
        std::fs::write(dir.join("a.rlib"), [0_u8; 100]).unwrap();
        std::fs::write(dir.join("deps/nested/b.rlib"), [0_u8; 23]).unwrap();
        let size = dir_size(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(size, 123);
    }

    #[test]
    fn development_windows_have_independent_slots_and_both_block_cache_reclaim() {
        let root = std::env::temp_dir().join(format!("sovra-dev-slots-{}", std::process::id()));
        let primary = acquire_lock(&WatchLock::path(&root)).unwrap();
        let path = watch_state_dir(&root).join("second/watch.lock");
        let second = acquire_lock(&path).unwrap();
        assert!(acquire_lock(&path).is_err());
        drop(primary);
        assert!(try_watch_lock(&root).is_err());
        drop(second);
        drop(try_watch_lock(&root).unwrap());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_running_copy_is_shown_replaced_or_left_alone() {
        let ordinary = Options::default();
        let replace = Options {
            replace: true,
            ..ordinary
        };
        let earlier = || Copy::Earlier {
            line: "Sovra is already running.".into(),
        };
        // Whether or not the terminal that started it still holds the slot.
        for free in [false, true] {
            assert!(matches!(plan(earlier(), free, ordinary), Plan::Show { .. }));
            assert_eq!(plan(earlier(), free, replace), Plan::Replace);
            assert_eq!(plan(Copy::Closing, free, ordinary), Plan::Launch);
            let other = || Copy::Other {
                program: "/opt/sovra".into(),
            };
            for options in [ordinary, replace] {
                let Plan::Foreign { program } = plan(other(), free, options) else {
                    panic!("somebody else's Sovra is never stopped")
                };
                assert!(foreign(&program, true).contains("/opt/sovra) is using"));
                // It may have no window at all, so the words must lead somewhere.
                let unseen = foreign(&program, false);
                assert!(unseen.contains("'/opt/sovra' --show"));
                assert!(unseen.contains("'/opt/sovra' --stop-agents"));
                assert!(matches!(plan(Copy::Silent, free, options), Plan::Refuse(_)));
            }
        }
        assert_eq!(plan(Copy::Unknown, true, replace), Plan::Launch);
        assert!(matches!(
            plan(Copy::Unknown, false, replace),
            Plan::Refuse(_)
        ));
    }

    #[test]
    fn dev_flags_go_in_any_order_and_only_once() {
        let parse = |flags: &[&str]| {
            Options::parse(
                &flags
                    .iter()
                    .map(|flag| (*flag).to_owned())
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(parse(&[]).unwrap(), Options::default());
        let both = Options {
            second: true,
            replace: true,
        };
        assert_eq!(parse(&["--second", "--replace"]).unwrap(), both);
        assert_eq!(parse(&["--replace", "--second"]).unwrap(), both);
        assert!(parse(&["--replace", "--replace"]).is_err());
        assert!(parse(&["--watch"]).is_err());
    }

    #[test]
    fn missing_directory_has_no_size() {
        assert_eq!(dir_size(Path::new("/nonexistent/sovra/target")), 0);
    }

    #[test]
    fn exceeding_dev_budget_preserves_live_build_outputs() {
        let dir = std::env::temp_dir().join(format!("sovra-xtask-budget-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("debug/deps")).unwrap();
        let binary = dir.join("debug/deps/running-test");
        let contents = b"build output still needed by the watcher and CI";
        std::fs::write(&binary, contents).unwrap();

        report_budget(&dir, 1);

        assert_eq!(std::fs::read(&binary).unwrap(), contents);
        assert_eq!(dir_size(&dir), contents.len() as u64);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parses_first_worktree_path_from_porcelain_output() {
        let porcelain =
            b"worktree /repo/primary\0HEAD abc\0branch refs/heads/main\0\0worktree /repo/linked\0";
        assert_eq!(
            parse_primary_worktree_path(porcelain),
            Some("/repo/primary")
        );
        assert_eq!(parse_primary_worktree_path(b"HEAD abc\0"), None);
    }
}
