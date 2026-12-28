//! Tracing setup: daily-rolling file log (two weeks kept), plus stderr in debug
//! builds. Installed builds log at `info`; debug builds log our crates at `debug`.
//!
//! Filter with `RUST_LOG` (e.g. `RUST_LOG=sovra_runtime=trace`).

use std::path::Path;

use anyhow::Context as _;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, Layer as _, fmt};

/// A development build explains itself; an installed one writes only what a
/// problem report needs, so its log folder stays small.
const DEFAULT_FILTER: &str = if cfg!(debug_assertions) {
    "info,sovra_core=debug,sovra_runtime=debug,sovra_ui=debug,sovra=debug"
} else {
    "info"
};

/// One file a day, so this is two weeks. Older files are removed when a new one
/// starts; without a limit the folder grew for as long as the app was installed.
const KEPT_LOG_FILES: usize = 14;

/// Installs the global subscriber. Keep the returned guard alive for the whole of
/// `main`; dropping it flushes buffered log lines.
pub(crate) fn init(log_dir: &Path) -> anyhow::Result<WorkerGuard> {
    std::fs::create_dir_all(log_dir)
        .with_context(|| format!("failed to create log directory {}", log_dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(log_dir, std::fs::Permissions::from_mode(0o700));
    }
    let appender = tracing_appender::rolling::RollingFileAppender::builder()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        // The same names as before (`sovra.log.2026-12-08`), so files written by
        // earlier versions are counted and pruned too.
        .filename_prefix("sovra.log")
        .max_log_files(KEPT_LOG_FILES)
        .build(log_dir)
        .with_context(|| format!("failed to open the log file in {}", log_dir.display()))?;
    let (file_writer, guard) = tracing_appender::non_blocking(appender);
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));

    let stderr = cfg!(debug_assertions).then(|| fmt::layer().with_writer(std::io::stderr).boxed());
    tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_ansi(false).with_writer(file_writer))
        .with(stderr)
        .try_init()
        .context("failed to install the tracing subscriber")?;
    Ok(guard)
}
