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
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use rayon::prelude::*;

use cap_std::fs::Dir;
use regex::RegexBuilder;
use sovra_core::code::{
    Before, FolderEntry, Found, GrepMatch, MAX_LINE_CHARS, MAX_RESULTS, MAX_TEXT_BYTES, MediaImage,
    PathPattern, ProjectFileError, ProjectFiles, ProjectMedia, ProjectPath, resolve,
};
use sovra_core::vault::is_encrypted_blob;
use sovra_core::{SharedVaultCipher, VaultError};

/// Most pictures one `read_file` hands the model (a PDF can hold many).
const MAX_MEDIA_IMAGES: usize = 4;

/// Snapshots may hold files too large to edit as text (a write can replace any file).
const MAX_SNAPSHOT_BYTES: u64 = 64 * 1024 * 1024;
const SNAPSHOTS_VAULT_DOMAIN: &str = "code/snapshots";
const VAULT_ENVELOPE_OVERHEAD: u64 = 1024;
/// Bounds a hostile pattern's compiled size; ripgrep uses the same order of magnitude.
const MAX_REGEX_BYTES: usize = 1024 * 1024;
/// Files a search opens before it gives up, so a huge tree can't stall a turn.
const MAX_SEARCHED_FILES: usize = 20_000;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct LocalProjectFiles {
    snapshots: PathBuf,
    writes: Arc<Mutex<()>>,
    vault: SharedVaultCipher,
}

impl LocalProjectFiles {
    /// `snapshots` is a private app folder (e.g. `data_dir/code/snapshots`).
    pub fn new(snapshots: PathBuf) -> Self {
        Self {
            snapshots,
            writes: Arc::new(Mutex::new(())),
            vault: SharedVaultCipher::plaintext(),
        }
    }

    #[must_use]
    pub fn with_vault(mut self, vault: SharedVaultCipher) -> Self {
        self.vault = vault;
        self
    }

    /// Atomically encrypts (`encrypt = true`) or decrypts (`encrypt = false`) all
    /// rewind snapshot files in `self.snapshots`.
    pub fn migrate_snapshots_vault(&self, encrypt: bool) -> Result<(), ProjectFileError> {
        let _write = self.writes.lock().unwrap_or_else(PoisonError::into_inner);
        self.vault
            .cipher()
            .map_err(|error| vault_project_error("snapshots", &error))?;
        if encrypt && !self.vault.is_unlocked() {
            return Err(ProjectFileError::Io {
                path: "snapshots".to_owned(),
                message: "Local encryption must be unlocked before encrypting snapshots."
                    .to_owned(),
            });
        }
        let entries = match std::fs::read_dir(&self.snapshots) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(io_error("snapshots", &error)),
        };
        for entry in entries {
            let entry = entry.map_err(|error| io_error("snapshots", &error))?;
            if !entry
                .file_type()
                .map_err(|error| io_error("snapshots", &error))?
                .is_file()
            {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if self.snapshot_path(&name).is_err() {
                continue;
            }
            let path = entry.path();
            let raw = read_snapshot_file(&path, &name)?;
            let transformed = if encrypt {
                if is_encrypted_blob(&raw) {
                    continue;
                }
                self.vault
                    .encrypt_for(SNAPSHOTS_VAULT_DOMAIN, name.as_bytes(), &raw)
                    .map_err(|error| vault_project_error(&name, &error))?
            } else {
                if !is_encrypted_blob(&raw) {
                    continue;
                }
                self.vault
                    .decrypt_for(SNAPSHOTS_VAULT_DOMAIN, name.as_bytes(), &raw)
                    .map_err(|error| vault_project_error(&name, &error))?
            };
            let temp = temp_sibling(&path);
            write_synced(&temp, &transformed)
                .and_then(|()| std::fs::rename(&temp, &path))
                .map_err(|error| {
                    let _ = std::fs::remove_file(&temp);
                    io_error(&name, &error)
                })?;
        }
        Ok(())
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

    fn read_media(&self, root: &str, relative: &str) -> Result<ProjectMedia, ProjectFileError> {
        let dir = open_root(root)?;
        let path = inside(root, relative)?;
        let bytes = read_bounded(&dir, &path, relative, sovra_core::files::MAX_FILE_BYTES)?;
        let name = relative.rsplit('/').next().unwrap_or(relative);
        // The same reader as chat attachments: a picture comes back as media, a
        // PDF as its text.
        let content = crate::prepare_bytes("code-read", name, &bytes).map_err(|error| {
            ProjectFileError::Io {
                path: relative.to_owned(),
                message: error.0,
            }
        })?;
        let images: Vec<MediaImage> = content
            .media
            .into_iter()
            .filter(|part| part.mime_type.starts_with("image/"))
            .take(MAX_MEDIA_IMAGES)
            .map(|part| MediaImage {
                mime_type: part.mime_type,
                data: part.data,
            })
            .collect();
        let text = if content.text.trim().is_empty() && !images.is_empty() {
            "Image read successfully".to_owned()
        } else {
            content.text
        };
        Ok(ProjectMedia { text, images })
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
        let walked = walk(root, relative)?;
        let mut truncated = walked.truncated;
        for path in walked.items {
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
        let walked = walk(root, relative)?;
        let truncated = walked.truncated;
        let mut candidates = walked
            .items
            .into_iter()
            .filter(|path| include.is_empty() || include.iter().any(|p| p.matches(path)))
            .filter(|path| visible(path));
        // Dense searches often reach the result limit in the first few files.
        // Avoid scheduling speculative reads until that cheap prefix is exhausted.
        let mut reader = SearchReader::new(&dir);
        for path in candidates.by_ref().take(8) {
            if append_matches(&mut items, reader.grep(&path, &regex)) {
                return Ok(Found {
                    items,
                    truncated: true,
                });
            }
        }
        loop {
            let batch: Vec<_> = candidates.by_ref().take(64).collect();
            if batch.is_empty() {
                break;
            }
            let found: Vec<_> = match search_pool() {
                Some(pool) => pool.install(|| {
                    batch
                        .par_chunks(16)
                        .map(|paths| {
                            let regex = regex.clone();
                            let mut reader = SearchReader::new(&dir);
                            paths
                                .iter()
                                .map(|path| reader.grep(path, &regex))
                                .collect::<Vec<_>>()
                        })
                        .collect::<Vec<_>>()
                        .into_iter()
                        .flatten()
                        .collect()
                }),
                None => batch.iter().map(|path| reader.grep(path, &regex)).collect(),
            };
            // Indexed parallel iteration preserves walker order. Only four reads
            // run at once, and each batch keeps at most 64 bounded result lists.
            for matches in found {
                if append_matches(&mut items, matches) {
                    return Ok(Found {
                        items,
                        truncated: true,
                    });
                }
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

    fn write_text_checked(
        &self,
        root: &str,
        relative: &str,
        expected: Option<&str>,
        text: &str,
        checkpoint: bool,
    ) -> Result<Option<Before>, ProjectFileError> {
        let _write = self.writes.lock().unwrap_or_else(PoisonError::into_inner);
        if u64::try_from(text.len()).unwrap_or(u64::MAX) > MAX_TEXT_BYTES {
            return Err(ProjectFileError::TooLarge(relative.to_owned()));
        }
        let check = || {
            let current = match self.read_text(root, relative) {
                Ok(text) => Some(text),
                Err(ProjectFileError::NotFound(_)) => None,
                Err(error) => return Err(error),
            };
            if current.as_deref() != expected {
                return Err(ProjectFileError::Io {
                    path: relative.to_owned(),
                    message: "Changed on disk since this change was prepared. Read the file again before editing.".into(),
                });
            }
            Ok(())
        };
        check()?;
        let before = checkpoint
            .then(|| self.snapshot(root, relative))
            .transpose()?;
        // Snapshot IO can give an external editor time to save. Check again at
        // the commit boundary; our own editor/helper writes share this lock.
        check()?;
        write_project(root, relative, text.as_bytes())?;
        Ok(before)
    }

    fn snapshot(&self, root: &str, relative: &str) -> Result<Before, ProjectFileError> {
        let cipher = self
            .vault
            .cipher()
            .map_err(|error| vault_project_error(relative, &error))?;
        let dir = open_root(root)?;
        let path = inside(root, relative)?;
        let bytes = match read_bounded(&dir, &path, relative, MAX_SNAPSHOT_BYTES) {
            Ok(bytes) => bytes,
            Err(ProjectFileError::NotFound(_)) => return Ok(Before::Missing),
            Err(error) => return Err(error),
        };
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let stored = self.snapshot_path(&hash)?;
        // A copy cut short by a power loss keeps its name; only a verified copy is
        // reused, anything else is written again.
        let kept = if let Some(cipher) = &cipher {
            std::fs::metadata(&stored).is_ok_and(|meta| {
                meta.is_file()
                    && meta.len() >= bytes.len() as u64
                    && meta.len() <= (bytes.len() as u64).saturating_add(VAULT_ENVELOPE_OVERHEAD)
            }) && read_snapshot_file(&stored, relative)
                .ok()
                .filter(|raw| is_encrypted_blob(raw))
                .and_then(|raw| {
                    cipher
                        .decrypt(SNAPSHOTS_VAULT_DOMAIN, hash.as_bytes(), &raw)
                        .ok()
                })
                .is_some_and(|plain| plain == bytes)
        } else {
            std::fs::metadata(&stored)
                .is_ok_and(|kept| kept.is_file() && kept.len() == bytes.len() as u64)
        };
        if !kept {
            let payload = match cipher {
                Some(cipher) => cipher
                    .encrypt(SNAPSHOTS_VAULT_DOMAIN, hash.as_bytes(), &bytes)
                    .map_err(|error| vault_project_error(relative, &error))?,
                None => bytes,
            };
            let snapshot_error = |e: &io::Error| ProjectFileError::Io {
                path: relative.to_owned(),
                message: format!("couldn't store the rewind snapshot: {e}"),
            };
            create_private_dir(&self.snapshots).map_err(|e| snapshot_error(&e))?;
            let temp = temp_sibling(&stored);
            write_synced(&temp, &payload)
                .and_then(|()| std::fs::rename(&temp, &stored))
                .map_err(|e| {
                    let _ = std::fs::remove_file(&temp);
                    snapshot_error(&e)
                })?;
        }
        Ok(Before::Content { hash })
    }

    fn restore(&self, root: &str, relative: &str, before: &Before) -> Result<(), ProjectFileError> {
        let _write = self.writes.lock().unwrap_or_else(PoisonError::into_inner);
        self.put_back(root, relative, before)
    }

    fn restore_checked(
        &self,
        root: &str,
        files: &[sovra_core::code::RestoreFile],
    ) -> Result<(), ProjectFileError> {
        let _write = self.writes.lock().unwrap_or_else(PoisonError::into_inner);
        // Nothing is written until every file still holds what the helper left.
        // Taking the snapshot also keeps those bytes, so a failed restore can be
        // put back.
        for file in files {
            if self.snapshot(root, &file.path)? != file.expected {
                return Err(ProjectFileError::Io {
                    path: file.path.clone(),
                    message: "Changed since the helper's edit. Nothing was restored, so your newer edit is kept.".into(),
                });
            }
        }
        for (done, file) in files.iter().enumerate() {
            if let Err(error) = self.put_back(root, &file.path, &file.before) {
                for earlier in files[..done].iter().rev() {
                    // Only undo our own write: an edit made meanwhile stays.
                    if self
                        .snapshot(root, &earlier.path)
                        .is_ok_and(|now| now == earlier.before)
                    {
                        let _ = self.put_back(root, &earlier.path, &earlier.expected);
                    }
                }
                return Err(error);
            }
        }
        Ok(())
    }
}

impl LocalProjectFiles {
    /// Returns one file to a stored state. The caller holds the write lock.
    fn put_back(
        &self,
        root: &str,
        relative: &str,
        before: &Before,
    ) -> Result<(), ProjectFileError> {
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
                self.vault
                    .cipher()
                    .map_err(|error| vault_project_error(relative, &error))?;
                let stored = self.snapshot_path(hash)?;
                let raw = read_snapshot_file(&stored, relative).map_err(|e| match e {
                    ProjectFileError::Io { message, .. } => ProjectFileError::Io {
                        path: relative.to_owned(),
                        message: format!("the rewind snapshot is missing: {message}"),
                    },
                    other => other,
                })?;
                let bytes = self
                    .vault
                    .decrypt_for(SNAPSHOTS_VAULT_DOMAIN, hash.as_bytes(), &raw)
                    .map_err(|error| vault_project_error(relative, &error))?;
                if blake3::hash(&bytes).to_hex().as_str() != hash {
                    return Err(ProjectFileError::Io {
                        path: relative.to_owned(),
                        message: "the rewind snapshot is damaged".to_owned(),
                    });
                }
                write_project(root, relative, &bytes)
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
    // Asked before opening: opening a named pipe waits for a writer that may never
    // come, and callers hold the write lock while they read.
    let kind = dir.metadata(path).map_err(|e| io_error(relative, &e))?;
    if kind.is_dir() {
        return Err(ProjectFileError::IsFolder(relative.to_owned()));
    }
    if !kind.is_file() {
        return Err(ProjectFileError::Io {
            path: relative.to_owned(),
            message: "not a regular file".to_owned(),
        });
    }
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

/// A process-wide bound prevents simultaneous Code searches from multiplying
/// worker counts. Failure to create workers retains the serial implementation.
fn search_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism()
            .map_or(1, std::num::NonZeroUsize::get)
            .min(4);
        if threads < 2 {
            return None;
        }
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|index| format!("sovra-search-{index}"))
            .build()
            .ok()
    })
    .as_ref()
}

struct SearchReader<'a> {
    root: &'a Dir,
    parent: Option<(PathBuf, Dir)>,
}

impl<'a> SearchReader<'a> {
    fn new(root: &'a Dir) -> Self {
        Self { root, parent: None }
    }

    fn grep(&mut self, path: &str, regex: &regex::Regex) -> Vec<GrepMatch> {
        let full = Path::new(path);
        // A short-lived child capability avoids reopening every ancestor for each
        // sibling file. It can only narrow the project's authority. Never cache it
        // across searches, and never open candidates before the visibility check.
        let parent = full.parent().filter(|path| !path.as_os_str().is_empty());
        if let Some(parent) = parent
            && self.parent.as_ref().is_none_or(|(path, _)| path != parent)
        {
            self.parent = self
                .root
                .open_dir(parent)
                .ok()
                .map(|dir| (parent.to_owned(), dir));
        }
        let bytes = match (parent, self.parent.as_ref(), full.file_name()) {
            (Some(parent), Some((cached, dir)), Some(name)) if parent == cached => {
                read_bounded(dir, Path::new(name), path, MAX_TEXT_BYTES)
            }
            _ => read_bounded(self.root, full, path, MAX_TEXT_BYTES),
        };
        grep_bytes(bytes, path, regex)
    }
}

#[cfg(test)]
fn grep_file(dir: &Dir, path: &str, regex: &regex::Regex) -> Vec<GrepMatch> {
    grep_bytes(
        read_bounded(dir, Path::new(path), path, MAX_TEXT_BYTES),
        path,
        regex,
    )
}

fn grep_bytes(
    bytes: Result<Vec<u8>, ProjectFileError>,
    path: &str,
    regex: &regex::Regex,
) -> Vec<GrepMatch> {
    let Ok(bytes) = bytes else {
        return Vec::new();
    };
    if bytes.iter().take(8192).any(|b| *b == 0) {
        return Vec::new();
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Vec::new();
    };
    text.lines()
        .enumerate()
        .filter(|(_, line)| regex.is_match(line))
        .take(MAX_RESULTS + 1)
        .map(|(index, line)| GrepMatch {
            path: path.to_owned(),
            line: index + 1,
            text: line.chars().take(MAX_LINE_CHARS).collect(),
        })
        .collect()
}

/// The extra match proves truncation; exactly `MAX_RESULTS` alone does not.
fn append_matches(items: &mut Vec<GrepMatch>, found: Vec<GrepMatch>) -> bool {
    for found in found {
        if items.len() == MAX_RESULTS {
            return true;
        }
        items.push(found);
    }
    false
}

/// Project-relative paths of the regular files under `relative`, skipping `.git` and
/// what git ignores. Symlinks are listed by `ignore` as links and skipped here.
fn walk(root: &str, relative: &str) -> Result<Found<String>, ProjectFileError> {
    let start_relative = inside(root, relative)?;
    let root_path = std::fs::canonicalize(root).map_err(|e| io_error(root, &e))?;
    let start = std::fs::canonicalize(root_path.join(&start_relative))
        .map_err(|e| io_error(relative, &e))?;
    // The walker follows its start path, so a linked start folder must stay inside.
    if !start.starts_with(&root_path) {
        return Err(ProjectFileError::Escapes(relative.to_owned()));
    }
    // One file is searched on its own, as `OpenCode`'s `grep` path allows.
    if start.is_file() {
        let Ok(path) = start.strip_prefix(&root_path) else {
            return Err(ProjectFileError::Escapes(relative.to_owned()));
        };
        let parts: Vec<_> = path
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect();
        return Ok(Found {
            items: vec![parts.join("/")],
            truncated: false,
        });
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
    let mut truncated = false;
    for entry in walker {
        let Ok(entry) = entry else {
            truncated = true;
            continue;
        };
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        if paths.len() == MAX_SEARCHED_FILES {
            truncated = true;
            break;
        }
        let Ok(path) = entry.path().strip_prefix(&root_path) else {
            continue;
        };
        let parts: Vec<_> = path
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect();
        paths.push(parts.join("/"));
    }
    Ok(Found {
        items: paths,
        truncated,
    })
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
    // Renaming over a link replaces the link and leaves the file it names unchanged,
    // while a read follows it. Write where the read came from. A link that leads
    // nowhere, or out of the project, is replaced as before.
    let path = if dir
        .symlink_metadata(&path)
        .is_ok_and(|entry| entry.is_symlink())
    {
        dir.canonicalize(&path).unwrap_or(path)
    } else {
        path
    };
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
    let written = dir
        .create(&temp)
        .and_then(|mut file| {
            use std::io::Write as _;
            file.write_all(content)?;
            // The bytes reach the disk before the name does, so a power loss leaves
            // the old file or the new one, never an empty one.
            file.sync_all()
        })
        .and_then(|()| {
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
    // Best effort: the rename itself is made durable where folders can be synced.
    #[cfg(unix)]
    if let Ok(folder) = dir.open(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    ) {
        let _ = folder.sync_all();
    }
    Ok(())
}

/// Writes a file outside the project and waits until it is on disk.
fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn read_snapshot_file(path: &Path, label: &str) -> Result<Vec<u8>, ProjectFileError> {
    let limit = MAX_SNAPSHOT_BYTES.saturating_add(VAULT_ENVELOPE_OVERHEAD);
    let file = std::fs::File::open(path).map_err(|error| ProjectFileError::Io {
        path: label.to_owned(),
        message: error.to_string(),
    })?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| ProjectFileError::Io {
            path: label.to_owned(),
            message: error.to_string(),
        })?;
    if bytes.len() as u64 > limit {
        return Err(ProjectFileError::TooLarge(label.to_owned()));
    }
    Ok(bytes)
}

fn vault_project_error(path: &str, error: &VaultError) -> ProjectFileError {
    ProjectFileError::Io {
        path: path.to_owned(),
        message: error.to_string(),
    }
}
