//! Read OAuth client values from local dotenv files without evaluating them,
//! and locate the primary checkout from a linked Git worktree.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

/// `KEY=value` lines; `#` comments, blank lines and surrounding quotes are ignored.
pub(crate) fn lookup(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            return None;
        }
        let (name, value) = trimmed.split_once('=')?;
        if name.trim().trim_start_matches("export ").trim() != key {
            return None;
        }
        let value = value.trim().trim_matches(['"', '\'']).trim();
        (!value.is_empty()).then(|| value.to_owned())
    })
}

/// If `repo_root` is a linked Git worktree (`.git` is a regular file pointing to
/// `gitdir: <path>`), returns the primary checkout root when it differs from
/// `repo_root` and exists on disk. Returns `None` for normal `.git` directories
/// or non-Git directories.
#[allow(
    dead_code,
    reason = "used by build.rs and unit tests; main.rs only calls lookup"
)]
pub(crate) fn primary_checkout_root(repo_root: &Path) -> Option<PathBuf> {
    let dot_git = repo_root.join(".git");
    if !dot_git.is_file() {
        return None;
    }
    let contents = std::fs::read_to_string(&dot_git).ok()?;
    let gitdir_raw = contents
        .lines()
        .find_map(|line| line.trim().strip_prefix("gitdir:"))?
        .trim();
    if gitdir_raw.is_empty() {
        return None;
    }
    let gitdir = resolve_path(repo_root, Path::new(gitdir_raw));

    let primary = common_dir_parent(&gitdir).or_else(|| git_ancestor_parent(&gitdir))?;
    if !primary.is_dir() {
        return None;
    }
    let primary_canon =
        std::fs::canonicalize(&primary).unwrap_or_else(|_| normalize_path(&primary));
    let repo_canon = std::fs::canonicalize(repo_root).unwrap_or_else(|_| normalize_path(repo_root));
    (primary_canon != repo_canon).then_some(primary_canon)
}

#[allow(
    dead_code,
    reason = "helper for primary_checkout_root used by build.rs"
)]
fn common_dir_parent(gitdir: &Path) -> Option<PathBuf> {
    let commondir_raw = std::fs::read_to_string(gitdir.join("commondir")).ok()?;
    let commondir_trimmed = commondir_raw.trim();
    if commondir_trimmed.is_empty() {
        return None;
    }
    let common_git = resolve_path(gitdir, Path::new(commondir_trimmed));
    let common_git =
        std::fs::canonicalize(&common_git).unwrap_or_else(|_| normalize_path(&common_git));
    common_git.parent().map(Path::to_path_buf)
}

#[allow(
    dead_code,
    reason = "helper for primary_checkout_root used by build.rs"
)]
fn git_ancestor_parent(gitdir: &Path) -> Option<PathBuf> {
    let gitdir = std::fs::canonicalize(gitdir).unwrap_or_else(|_| normalize_path(gitdir));
    gitdir
        .ancestors()
        .find(|ancestor| ancestor.file_name() == Some(OsStr::new(".git")))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
}

#[allow(
    dead_code,
    reason = "helper for primary_checkout_root used by build.rs"
)]
fn resolve_path(base: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

#[allow(
    dead_code,
    reason = "helper for primary_checkout_root used by build.rs"
)]
fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push(component);
                }
            }
            other => normalized.push(other),
        }
    }
    normalized
}
