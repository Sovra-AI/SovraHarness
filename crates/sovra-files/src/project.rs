//! Project-confined file IO for the Code helper (the core [`ProjectFiles`] port).
//!
//! Every read and write goes through a `cap-std` capability on the project folder, so
//! neither `..` nor a symlink can reach outside it. Searches walk with `ignore`
//! (ripgrep's walker), which skips what git ignores and never follows links, then read
//! each hit through the same capability. Rewind snapshots are content-addressed by
//! blake3 in an app-owned folder the composition root supplies.

use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use cap_std::fs::Dir;
use regex::RegexBuilder;
use sovra_core::code::{
    Before, FolderEntry, Found, GrepMatch, MAX_LINE_CHARS, MAX_RESULTS, MAX_TEXT_BYTES,
    PathPattern, ProjectFileError, ProjectFiles, ProjectPath, resolve,
};

/// Snapshots may hold files too large to edit as text (a write can replace any file).
const MAX_SNAPSHOT_BYTES: u64 = 64 * 1024 * 1024;
/// Bounds a hostile pattern's compiled size; ripgrep uses the same order of magnitude.
const MAX_REGEX_BYTES: usize = 1024 * 1024;
/// Files a search opens before it gives up, so a huge tree can't stall a turn.
const MAX_SEARCHED_FILES: usize = 20_000;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct LocalProjectFiles {
    snapshots: PathBuf,
    writes: Arc<Mutex<()>>,
}

impl LocalProjectFiles {
    /// `snapshots` is a private app folder (e.g. `data_dir/code/snapshots`).
    pub fn new(snapshots: PathBuf) -> Self {
        Self {
            snapshots,
            writes: Arc::new(Mutex::new(())),
        }
    }

    fn snapshot_path(&self, hash: &str) -> Result<PathBuf, ProjectFileError> {
        if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            Ok(self.snapshots.join(hash))
        } else {
            Err(ProjectFileError::Io {
                path: hash.to_owned(),
                message: "not a snapshot reference".to_owned(),
            })
        }
    }
}

impl ProjectFiles for LocalProjectFiles {
    fn read_text(&self, root: &str, relative: &str) -> Result<String, ProjectFileError> {
        let dir = open_root(root)?;
        let path = inside(root, relative)?;
        let bytes = read_bounded(&dir, &path, relative, MAX_TEXT_BYTES)?;
        String::from_utf8(bytes).map_err(|_| ProjectFileError::NotText(relative.to_owned()))
    }

    fn list(&self, root: &str, relative: &str) -> Result<Found<FolderEntry>, ProjectFileError> {
        let dir = open_root(root)?;
        let path = inside(root, relative)?;
        let folder = dir.open_dir(&path).map_err(|e| io_error(relative, &e))?;
        let mut items = Vec::new();
        for entry in folder.entries().map_err(|e| io_error(relative, &e))? {
            let entry = entry.map_err(|e| io_error(relative, &e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ".git" {
                continue;
            }
            let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            items.push(FolderEntry {
                path: join(relative, &name),
                is_folder,
            });
        }
        items.sort_by(|a, b| b.is_folder.cmp(&a.is_folder).then(a.path.cmp(&b.path)));
        let truncated = items.len() > MAX_RESULTS;
        items.truncate(MAX_RESULTS);
        Ok(Found { items, truncated })
    }

    fn glob(
        &self,
        root: &str,
        relative: &str,
        patterns: &[PathPattern],
        visible: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Found<String>, ProjectFileError> {
        let mut items = Vec::new();
        let mut truncated = false;
        for path in walk(root, relative)? {
            if !patterns.is_empty() && !patterns.iter().any(|p| p.matches(&path)) {
                continue;
            }
            if !visible(&path) {
                continue;
            }
            if items.len() == MAX_RESULTS {
                truncated = true;
                break;
            }
            items.push(path);
        }
        items.sort();
        Ok(Found { items, truncated })
    }

    fn grep(
        &self,
        root: &str,
        relative: &str,
        regex: &str,
        include: &[PathPattern],
        visible: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Found<GrepMatch>, ProjectFileError> {
        let regex = RegexBuilder::new(regex)
            .size_limit(MAX_REGEX_BYTES)
            .build()
            .map_err(|e| ProjectFileError::Pattern(e.to_string()))?;
        let dir = open_root(root)?;
        let mut items = Vec::new();
        let mut truncated = false;
        let candidates = walk(root, relative)?
            .into_iter()
            .filter(|path| include.is_empty() || include.iter().any(|p| p.matches(path)))
            .filter(|path| visible(path));
        for (searched, path) in candidates.enumerate() {
            if searched == MAX_SEARCHED_FILES {
                truncated = true;
                break;
            }
            // Unreadable, binary or oversized files are skipped, as ripgrep does.
            let Ok(bytes) = read_bounded(&dir, Path::new(&path), &path, MAX_TEXT_BYTES) else {
                continue;
            };
            if bytes.iter().take(8192).any(|b| *b == 0) {
                continue;
            }
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            for (index, line) in text.lines().enumerate() {
                if !regex.is_match(line) {
                    continue;
                }
                if items.len() == MAX_RESULTS {
                    truncated = true;
                    break;
                }
                items.push(GrepMatch {
                    path: path.clone(),
                    line: index + 1,
                    text: line.chars().take(MAX_LINE_CHARS).collect(),
                });
            }
            if truncated {
                break;
            }
        }
        Ok(Found { items, truncated })
    }

    fn write(&self, root: &str, relative: &str, content: &[u8]) -> Result<(), ProjectFileError> {
        let _write = self.writes.lock().unwrap_or_else(PoisonError::into_inner);
        write_project(root, relative, content)
    }

    fn save_text(
        &self,
        root: &str,
        relative: &str,
        expected: &str,
        text: &str,
    ) -> Result<(), ProjectFileError> {
        let _write = self.writes.lock().unwrap_or_else(PoisonError::into_inner);
        if u64::try_from(text.len()).unwrap_or(u64::MAX) > MAX_TEXT_BYTES {
            return Err(ProjectFileError::TooLarge(relative.to_owned()));
        }
        if self.read_text(root, relative)? != expected {
            return Err(ProjectFileError::Io {
                path: relative.to_owned(),
                message: "Changed on disk. Your edits are kept; reload or compare before saving."
                    .into(),
            });
        }
        write_project(root, relative, text.as_bytes())
    }

    fn snapshot(&self, root: &str, relative: &str) -> Result<Before, ProjectFileError> {
        let dir = open_root(root)?;
        let path = inside(root, relative)?;
        let bytes = match read_bounded(&dir, &path, relative, MAX_SNAPSHOT_BYTES) {
            Ok(bytes) => bytes,
            Err(ProjectFileError::NotFound(_)) => return Ok(Before::Missing),
            Err(error) => return Err(error),
        };
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let stored = self.snapshot_path(&hash)?;
        if !stored.exists() {
            let snapshot_error = |e: &io::Error| ProjectFileError::Io {
                path: relative.to_owned(),
                message: format!("couldn't store the rewind snapshot: {e}"),
            };
            create_private_dir(&self.snapshots).map_err(|e| snapshot_error(&e))?;
            let temp = temp_sibling(&stored);
            std::fs::write(&temp, &bytes)
                .and_then(|()| std::fs::rename(&temp, &stored))
                .map_err(|e| {
                    let _ = std::fs::remove_file(&temp);
                    snapshot_error(&e)
                })?;
        }
        Ok(Before::Content { hash })
    }

    fn restore(&self, root: &str, relative: &str, before: &Before) -> Result<(), ProjectFileError> {
        match before {
            Before::Missing => {
                let dir = open_root(root)?;
                let path = inside(root, relative)?;
                match dir.remove_file(&path) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => {
                        Err(io_error(relative, &error))
                    }
                    _ => Ok(()),
                }
            }
            Before::Content { hash } => {
                let stored = self.snapshot_path(hash)?;
                let bytes = std::fs::read(&stored).map_err(|e| ProjectFileError::Io {
                    path: relative.to_owned(),
                    message: format!("the rewind snapshot is missing: {e}"),
                })?;
                if blake3::hash(&bytes).to_hex().as_str() != hash {
                    return Err(ProjectFileError::Io {
                        path: relative.to_owned(),
                        message: "the rewind snapshot is damaged".to_owned(),
                    });
                }
                self.write(root, relative, &bytes)
            }
        }
    }
}

fn open_root(root: &str) -> Result<Dir, ProjectFileError> {
    Dir::open_ambient_dir(root, cap_std::ambient_authority()).map_err(|e| io_error(root, &e))
}

/// Refuses lexical escapes before the capability refuses link escapes.
fn inside(root: &str, relative: &str) -> Result<PathBuf, ProjectFileError> {
    match resolve(root, relative) {
        ProjectPath::Inside(path) if path.is_empty() => Ok(PathBuf::from(".")),
        ProjectPath::Inside(path) => Ok(PathBuf::from(path)),
        ProjectPath::Outside(_) => Err(ProjectFileError::Escapes(relative.to_owned())),
    }
}

fn read_bounded(
    dir: &Dir,
    path: &Path,
    relative: &str,
    limit: u64,
) -> Result<Vec<u8>, ProjectFileError> {
    let file = dir.open(path).map_err(|e| io_error(relative, &e))?;
    let metadata = file.metadata().map_err(|e| io_error(relative, &e))?;
    if metadata.is_dir() {
        return Err(ProjectFileError::IsFolder(relative.to_owned()));
    }
    if metadata.len() > limit {
        return Err(ProjectFileError::TooLarge(relative.to_owned()));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io_error(relative, &e))?;
    if bytes.len() as u64 > limit {
        return Err(ProjectFileError::TooLarge(relative.to_owned()));
    }
    Ok(bytes)
}

/// Project-relative paths of the regular files under `relative`, skipping `.git` and
/// what git ignores. Symlinks are listed by `ignore` as links and skipped here.
fn walk(root: &str, relative: &str) -> Result<Vec<String>, ProjectFileError> {
    let start_relative = inside(root, relative)?;
    let root_path = std::fs::canonicalize(root).map_err(|e| io_error(root, &e))?;
    let start = std::fs::canonicalize(root_path.join(&start_relative))
        .map_err(|e| io_error(relative, &e))?;
    // The walker follows its start path, so a linked start folder must stay inside.
    if !start.starts_with(&root_path) {
        return Err(ProjectFileError::Escapes(relative.to_owned()));
    }
    if !start.is_dir() {
        return Err(ProjectFileError::NotFolder(relative.to_owned()));
    }
    let walker = ignore::WalkBuilder::new(&start)
        .hidden(false)
        .git_ignore(true)
        .git_exclude(true)
        .git_global(false)
        .require_git(false)
        .follow_links(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build();
    let mut paths = Vec::new();
    for entry in walker.flatten() {
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let Ok(path) = entry.path().strip_prefix(&root_path) else {
            continue;
        };
        let parts: Vec<_> = path
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect();
        paths.push(parts.join("/"));
        if paths.len() >= MAX_SEARCHED_FILES {
            break;
        }
    }
    Ok(paths)
}

fn join(folder: &str, name: &str) -> String {
    let folder = folder.trim_matches('/');
    if folder.is_empty() || folder == "." {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

fn temp_sibling(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let unique = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!(".{name}.sovra-{}-{unique}.tmp", std::process::id()))
}

fn create_private_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn io_error(path: &str, error: &io::Error) -> ProjectFileError {
    let path = path.to_owned();
    match error.kind() {
        io::ErrorKind::NotFound => ProjectFileError::NotFound(path),
        io::ErrorKind::IsADirectory => ProjectFileError::IsFolder(path),
        io::ErrorKind::NotADirectory => ProjectFileError::NotFolder(path),
        // cap-std's refusal of a path that leaves the capability.
        io::ErrorKind::PermissionDenied
            if error.to_string().contains("outside of the filesystem") =>
        {
            ProjectFileError::Escapes(path)
        }
        _ => ProjectFileError::Io {
            path,
            message: error.to_string(),
        },
    }
}

#[cfg(test)]
#[path = "project_tests.rs"]
mod tests;

fn write_project(root: &str, relative: &str, content: &[u8]) -> Result<(), ProjectFileError> {
    let dir = open_root(root)?;
    let path = inside(root, relative)?;
    if relative.is_empty() {
        return Err(ProjectFileError::IsFolder(relative.to_owned()));
    }
    let existing = dir.metadata(&path).ok();
    if existing.as_ref().is_some_and(cap_std::fs::Metadata::is_dir) {
        return Err(ProjectFileError::IsFolder(relative.to_owned()));
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        // Checking first names a linked parent that leaves the project as an
        // escape, instead of the "file exists" `create_dir_all` would report.
        match dir.metadata(parent) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Err(ProjectFileError::NotFolder(relative.to_owned())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => dir
                .create_dir_all(parent)
                .map_err(|e| io_error(relative, &e))?,
            Err(error) => return Err(io_error(relative, &error)),
        }
    }
    let temp = temp_sibling(&path);
    let written = dir.write(&temp, content).and_then(|()| {
        // Keep an edited script executable.
        if let Some(metadata) = &existing {
            dir.set_permissions(&temp, metadata.permissions())?;
        }
        dir.rename(&temp, &dir, &path)
    });
    if let Err(error) = written {
        let _ = dir.remove_file(&temp);
        return Err(io_error(relative, &error));
    }
    Ok(())
}
