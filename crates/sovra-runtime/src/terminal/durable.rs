//! Replacing a settings file so that a crash or a power cut leaves either the
//! old file or the new one, never an empty or half-written one.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMPORARY: AtomicU64 = AtomicU64::new(0);

/// Replaces `path` with `bytes`: written to a new file beside it, synced to disk,
/// renamed over it, and the folder synced. The file is owner-only. Blocking.
pub(crate) fn replace_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("a settings file needs a name"))?
        .to_string_lossy();
    std::fs::create_dir_all(parent)?;
    // Unique per write, so two saves never share (and truncate) one temp file.
    let temporary = parent.join(format!(
        ".{name}.{}-{}.tmp",
        std::process::id(),
        NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
    ));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)?;
        #[cfg(unix)]
        std::fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// Moves a file that could not be read out of the way, so the next save does not
/// destroy it. Returns where it went. Blocking.
pub(crate) fn set_file_aside(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let kept = path.with_file_name(format!("{name}.unreadable-{stamp}"));
    match std::fs::rename(path, &kept) {
        Ok(()) => Some(kept),
        Err(error) => {
            tracing::warn!(%error, "could not keep an unreadable settings file");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_whole_and_leaves_no_temporary_behind() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("nested").join("rules.json");
        replace_file(&path, b"first").expect("first write");
        replace_file(&path, b"second").expect("second write");
        assert_eq!(std::fs::read(&path).expect("read"), b"second");
        let names: Vec<String> = std::fs::read_dir(path.parent().expect("parent"))
            .expect("list")
            .filter_map(|entry| Some(entry.ok()?.file_name().to_string_lossy().into_owned()))
            .collect();
        assert_eq!(names, ["rules.json"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn an_unreadable_file_is_kept_under_another_name() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("rules.json");
        std::fs::write(&path, b"{ damaged").expect("write");
        let kept = set_file_aside(&path).expect("kept");
        assert!(!path.exists());
        assert_eq!(std::fs::read(&kept).expect("read"), b"{ damaged");
        assert!(
            kept.file_name()
                .expect("name")
                .to_string_lossy()
                .starts_with("rules.json.unreadable-")
        );
        assert_eq!(set_file_aside(&path), None);
    }
}
