//! Keeps long tool output out of the helper's context, as `OpenCode` does: the
//! helper sees the start and a marker naming a file with the full text, which it can
//! read or search. Files live under `data_dir/tool-output`, are private to this
//! user, and are removed after seven days. The cut itself is
//! `sovra_core::code::truncate`.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest as _, Sha256};

use sovra_core::code::truncate::{
    MAX_OUTPUT_BYTES, MAX_OUTPUT_LINES, OUTPUT_DIRECTORY, OUTPUT_RETENTION_DAYS, bounded, cut,
    is_output_file, output_file_name,
};

#[derive(Debug)]
pub(super) struct ToolOutput {
    directory: PathBuf,
    counter: AtomicU64,
    /// The project's `tool_output.max_lines` / `max_bytes`; zero keeps the default.
    max_lines: std::sync::atomic::AtomicUsize,
    max_bytes: std::sync::atomic::AtomicUsize,
}

impl ToolOutput {
    pub(super) fn new(data_dir: &Path, session_id: &str) -> Self {
        let mut scope = String::with_capacity(64);
        for byte in Sha256::digest(session_id.as_bytes()) {
            let _ = write!(scope, "{byte:02x}");
        }
        Self {
            directory: data_dir.join(OUTPUT_DIRECTORY).join(scope),
            counter: AtomicU64::new(0),
            max_lines: std::sync::atomic::AtomicUsize::new(0),
            max_bytes: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Follows the project's `tool_output` setting from the next result on.
    pub(super) fn set_limits(&self, limits: sovra_core::code::ToolOutputLimits) {
        use std::sync::atomic::Ordering::Relaxed;
        self.max_lines.store(limits.max_lines.unwrap_or(0), Relaxed);
        self.max_bytes.store(limits.max_bytes.unwrap_or(0), Relaxed);
    }

    fn limits(&self) -> (usize, usize) {
        use std::sync::atomic::Ordering::Relaxed;
        let or = |value: usize, default: usize| if value == 0 { default } else { value };
        (
            or(self.max_lines.load(Relaxed), MAX_OUTPUT_LINES),
            or(self.max_bytes.load(Relaxed), MAX_OUTPUT_BYTES),
        )
    }

    /// Only this session's output namespace can become a read capability. The
    /// existing project adapter still rejects escaping symlinks and bounds bytes.
    pub(super) fn read_location(&self, path: &str) -> Option<(String, String)> {
        let path = Path::new(path);
        let name = path.file_name()?.to_str()?;
        (path.parent()? == self.directory && is_output_file(name)).then(|| {
            (
                self.directory.to_string_lossy().into_owned(),
                name.to_owned(),
            )
        })
    }

    /// `text` as the helper should read it: unchanged when it fits, otherwise the
    /// start, then where the full text was saved (or why it couldn't be).
    pub(super) async fn bound(&self, text: String) -> String {
        let (max_lines, max_bytes) = self.limits();
        let Some(cut) = cut(&text, max_lines, max_bytes) else {
            return text;
        };
        let path = self.directory.join(output_file_name(self.unique()));
        let directory = self.directory.clone();
        let target = path.clone();
        let saved = tokio::task::spawn_blocking(move || save(&directory, &target, &text))
            .await
            .unwrap_or_else(|_| Err("the save stopped unexpectedly".to_owned()));
        let shown_path = path.to_string_lossy();
        match &saved {
            Ok(()) => bounded(&cut, Ok(&shown_path)),
            Err(reason) => {
                tracing::warn!(%reason, "full tool output not saved");
                bounded(&cut, Err(reason))
            }
        }
    }

    /// Removes saved output older than the retention period. Only files named like
    /// saved output are touched.
    pub(super) async fn clean_up(&self) {
        let directory = self.directory.clone();
        let _ = tokio::task::spawn_blocking(move || {
            remove_older_than(
                &directory,
                Duration::from_secs(OUTPUT_RETENTION_DAYS * 24 * 60 * 60),
            );
        })
        .await;
    }

    /// Milliseconds since 1970 in the high bits and a counter in the low ones, so
    /// names sort by time and never collide within one run.
    fn unique(&self) -> u64 {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX >> 16)
            });
        (millis << 16) | (self.counter.fetch_add(1, Ordering::Relaxed) & 0xffff)
    }
}

fn save(directory: &Path, path: &Path, text: &str) -> Result<(), String> {
    crate::private_storage::private_directory(directory)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|error| error.to_string())?;
    file.write_all(text.as_bytes())
        .map_err(|error| error.to_string())
}

fn remove_older_than(directory: &Path, age: Duration) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        if !is_output_file(&entry.file_name().to_string_lossy()) {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|elapsed| elapsed > age);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::time::Duration;

    use super::{ToolOutput, remove_older_than};

    #[tokio::test]
    async fn long_output_is_cut_and_saved_whole() {
        let dir = tempfile::tempdir().expect("temp");
        let output = ToolOutput::new(dir.path(), "s1");
        assert_eq!(output.bound("short".to_owned()).await, "short");

        let mut long = String::new();
        for n in 0..2_500 {
            let _ = writeln!(long, "line {n}");
        }
        let shown = output.bound(long.clone()).await;
        let marker = shown.lines().last().expect("marker");
        assert!(
            marker.starts_with("[showing lines 1-2000 of 2500; full output saved to "),
            "{marker}"
        );
        let path = marker
            .trim_start_matches("[showing lines 1-2000 of 2500; full output saved to ")
            .trim_end_matches(']');
        assert_eq!(std::fs::read_to_string(path).expect("saved"), long);
        assert!(output.read_location(path).is_some());
        assert!(
            ToolOutput::new(dir.path(), "s1")
                .read_location(path)
                .is_some(),
            "resumed session retains access"
        );
        assert!(
            ToolOutput::new(dir.path(), "s2")
                .read_location(path)
                .is_none(),
            "other sessions cannot read this output"
        );
        assert!(output.read_location(&format!("{path}.txt")).is_none());
        assert!(
            output
                .read_location(&format!("{}/../secrets", output.directory.display()))
                .is_none()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(path).expect("meta").permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn clean_up_removes_only_old_saved_output() {
        let dir = tempfile::tempdir().expect("temp");
        std::fs::write(dir.path().join("tool_00000000000a"), "old").expect("write");
        std::fs::write(dir.path().join("notes.txt"), "keep").expect("write");
        remove_older_than(dir.path(), Duration::ZERO);
        assert!(!dir.path().join("tool_00000000000a").exists());
        assert!(dir.path().join("notes.txt").exists());
        std::fs::write(dir.path().join("tool_00000000000b"), "new").expect("write");
        remove_older_than(dir.path(), Duration::from_secs(3_600));
        assert!(dir.path().join("tool_00000000000b").exists());
    }
}
