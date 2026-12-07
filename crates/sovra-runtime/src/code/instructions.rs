//! Bounded project instructions, with git-root and worktree-aware inheritance.

use std::{
    fs::File,
    io::Read as _,
    path::{Path, PathBuf},
};

use sovra_core::code::{
    InstructionSource, MAX_INSTRUCTION_SOURCE_FILES, PathPattern, ProjectInstruction,
    classify_instruction_source,
};

const MAX_FILE_BYTES: u64 = 64 * 1024;
const MAX_TOTAL_BYTES: usize = 256 * 1024;
const MAX_DEPTH: usize = 128;

pub(super) struct Project {
    pub(super) folder: String,
    pub(super) files: Vec<ProjectInstruction>,
}

/// `globals` are instruction files outside any project (`~/.config/opencode/AGENTS.md`,
/// `~/.claude/CLAUDE.md`, Sovra's own), read first when they exist.
pub(super) async fn load(folder: String, globals: Vec<PathBuf>) -> Result<Project, String> {
    tokio::task::spawn_blocking(move || read_project(&folder, &globals))
        .await
        .map_err(|_| "Project instruction loading stopped unexpectedly.".to_owned())?
}

fn read_project(folder: &str, globals: &[PathBuf]) -> Result<Project, String> {
    let path = Path::new(folder);
    if !path.is_absolute() || folder.len() > 16_384 || folder.contains('\0') {
        return Err("Choose an absolute project folder on this computer.".into());
    }
    let folder = path.canonicalize().map_err(
        |_| "The project folder is unavailable. Check that it still exists and you can read it.",
    )?;
    if !folder.is_dir() {
        return Err("Choose a project folder, rather than a file.".into());
    }
    let root = git_root(&folder)?;
    let mut ancestors = Vec::new();
    for path in folder.ancestors().take(MAX_DEPTH) {
        ancestors.push(path);
        if path == root {
            break;
        }
    }
    if ancestors.last().is_none_or(|path| *path != root) {
        return Err("This project is nested too deeply to load its instructions.".into());
    }
    let mut files = Vec::new();
    let mut total = 0;
    let mut push = |path: String, text: String| -> Result<(), String> {
        total += text.len();
        if total > MAX_TOTAL_BYTES {
            return Err("Project instructions exceed 256 KiB in total. Shorten them before opening this project.".into());
        }
        files.push(ProjectInstruction { path, text });
        Ok(())
    };
    // A global file is the person's own standing instructions. The first that exists
    // wins, so `~/.claude/CLAUDE.md` stands in only when there is no OpenCode one.
    for path in globals {
        if let Some(text) = read_instruction(path)? {
            push(path.to_string_lossy().replace('\\', "/"), text)?;
            break;
        }
    }
    for ancestor in ancestors.into_iter().rev() {
        // Per folder, `CLAUDE.md` is only a fallback for a missing `AGENTS.md`.
        for name in ["AGENTS.md", "CLAUDE.md"] {
            let path = ancestor.join(name);
            if let Some(text) = read_instruction(&path)? {
                push(
                    path.strip_prefix(&root)
                        .map_err(|_| "Instructions escaped the project root.")?
                        .to_string_lossy()
                        .replace('\\', "/"),
                    text,
                )?;
                break;
            }
        }
    }
    let folder = folder
        .to_str()
        .ok_or("The project folder name must be valid UTF-8.")?
        .to_owned();
    Ok(Project { folder, files })
}

/// Files named by a project's `instructions` list, read the way `OpenCode` matches
/// them: a relative pattern is tried in the session folder and every folder up to the
/// project root, `~/` means the home folder, an absolute pattern is scanned from its
/// literal parent, and URLs are skipped. At most [`MAX_INSTRUCTION_SOURCE_FILES`]
/// files, each bounded like an `AGENTS.md`; unreadable entries are skipped, never
/// fatal, so a typo in the config can't keep a project from opening.
pub(super) async fn configured(
    folder: PathBuf,
    root: PathBuf,
    sources: Vec<String>,
    home: Option<PathBuf>,
) -> Vec<ProjectInstruction> {
    if sources.is_empty() {
        return Vec::new();
    }
    tokio::task::spawn_blocking(move || {
        let found = remembered_walk(
            &folder,
            &root,
            &sources,
            home.as_deref(),
            std::time::Instant::now(),
        );
        read_found(&root, found)
    })
    .await
    .unwrap_or_default()
}

/// How long the files a set of patterns found are reused. Every request, open,
/// resume, slash command and summary asks, and a pattern such as `**/*.md` walks
/// the whole project each time. The price: a new instruction file is first seen
/// up to this long after it appears. What the files say is read fresh each time.
const WALK_LIFETIME: std::time::Duration = std::time::Duration::from_secs(120);
/// Remembered walks; past this the oldest answers are simply walked again.
const MAX_REMEMBERED_WALKS: usize = 64;

#[derive(Clone, PartialEq, Eq, Hash)]
struct WalkKey {
    folder: PathBuf,
    root: PathBuf,
    sources: Vec<String>,
    home: Option<PathBuf>,
}

type Walks =
    std::sync::Mutex<std::collections::HashMap<WalkKey, (std::time::Instant, Vec<PathBuf>)>>;
static WALKS: std::sync::LazyLock<Walks> = std::sync::LazyLock::new(std::sync::Mutex::default);

/// [`find_configured`], reusing a walk made less than [`WALK_LIFETIME`] before
/// `now` for the same folder and patterns. The patterns are part of the key, so
/// editing them in the project's settings is seen at once. Patterns without
/// wildcards are single paths, cheap to look up, and are never remembered.
fn remembered_walk(
    folder: &Path,
    root: &Path,
    sources: &[String],
    home: Option<&Path>,
    now: std::time::Instant,
) -> Vec<PathBuf> {
    if !sources
        .iter()
        .any(|source| source.contains(['*', '?', '[']))
    {
        return find_configured(folder, root, sources, home);
    }
    let key = WalkKey {
        folder: folder.to_path_buf(),
        root: root.to_path_buf(),
        sources: sources.to_vec(),
        home: home.map(Path::to_path_buf),
    };
    let fresh = |walked: &std::time::Instant| {
        now.checked_duration_since(*walked)
            .is_some_and(|age| age < WALK_LIFETIME)
    };
    let lock = || {
        WALKS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    if let Some((_, found)) = lock().get(&key).filter(|(walked, _)| fresh(walked)) {
        return found.clone();
    }
    // The walk itself runs without the lock: another session may need its own.
    let found = find_configured(folder, root, sources, home);
    let mut walks = lock();
    walks.retain(|_, (walked, _)| fresh(walked));
    if walks.len() >= MAX_REMEMBERED_WALKS {
        walks.clear();
    }
    walks.insert(key, (now, found.clone()));
    found
}

#[cfg(test)]
fn read_configured(
    folder: &Path,
    root: &Path,
    sources: &[String],
    home: Option<&Path>,
) -> Vec<ProjectInstruction> {
    read_found(root, find_configured(folder, root, sources, home))
}

/// The files the configured patterns name, sorted and within the limit.
fn find_configured(
    folder: &Path,
    root: &Path,
    sources: &[String],
    home: Option<&Path>,
) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for source in sources {
        let Some(source) = classify_instruction_source(source) else {
            continue;
        };
        match source {
            InstructionSource::Url(url) => {
                tracing::info!(%url, "instructions from a web address are not read");
            }
            InstructionSource::Home(pattern) => {
                if let Some(home) = home {
                    found.extend(matches_under(home, &pattern, None));
                }
            }
            InstructionSource::Absolute(pattern) => {
                let path = Path::new(&pattern);
                if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
                    found.extend(matches_under(parent, &name.to_string_lossy(), None));
                }
            }
            InstructionSource::Relative(pattern) => {
                // A pattern that starts with `**/` finds the same files in a folder
                // whichever ancestor the walk starts from, so the folder walked a
                // moment ago is not walked again from its parent.
                let anywhere = pattern.replace('\\', "/").starts_with("**/");
                let mut walked: Option<&Path> = None;
                for ancestor in folder.ancestors().take(MAX_DEPTH) {
                    found.extend(matches_under(
                        ancestor,
                        &pattern,
                        walked.filter(|_| anywhere),
                    ));
                    walked = Some(ancestor);
                    if ancestor == root {
                        break;
                    }
                }
            }
        }
        if found.len() > MAX_INSTRUCTION_SOURCE_FILES * 4 {
            break;
        }
    }
    found.sort();
    found.dedup();
    found.truncate(MAX_INSTRUCTION_SOURCE_FILES);
    found
}

/// Reads the found files as they are now, within the total size limit.
fn read_found(root: &Path, found: Vec<PathBuf>) -> Vec<ProjectInstruction> {
    let mut files = Vec::new();
    let mut total = 0;
    for path in found {
        match read_instruction(&path) {
            Ok(Some(text)) => {
                total += text.len();
                if total > MAX_TOTAL_BYTES {
                    tracing::warn!("configured instructions exceed 256 KiB; the rest are skipped");
                    break;
                }
                let shown = path
                    .strip_prefix(root)
                    .map_or_else(|_| path.clone(), Path::to_path_buf);
                files.push(ProjectInstruction {
                    path: shown.to_string_lossy().replace('\\', "/"),
                    text,
                });
            }
            Ok(None) => {}
            Err(problem) => tracing::warn!(%problem, "configured instruction file skipped"),
        }
    }
    files
}

/// Regular files under `base` whose `/`-relative path matches `pattern`. A pattern
/// without wildcards is one path; one with them is walked to the depth it names
/// (`**` walks everything, within the depth bound), skipping dot folders unless the
/// pattern names them. Dependency and build folders ([`HEAVY_FOLDERS`]) are skipped
/// the same way, and so is `skip` (a folder the caller already walked). The walk
/// ends as soon as enough files are found.
fn matches_under(base: &Path, pattern: &str, skip: Option<&Path>) -> Vec<PathBuf> {
    let pattern = pattern.replace('\\', "/");
    if !pattern.contains(['*', '?', '[']) {
        let path = base.join(&pattern);
        return std::fs::symlink_metadata(&path)
            .is_ok_and(|m| m.is_file())
            .then_some(path)
            .into_iter()
            .collect();
    }
    let Some(matcher) = PathPattern::new(&pattern) else {
        return Vec::new();
    };
    let max_depth = if pattern.contains("**") {
        MAX_DEPTH.min(16)
    } else {
        pattern.split('/').count()
    };
    let mut out = Vec::new();
    let mut stack = vec![(base.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if out.len() >= MAX_INSTRUCTION_SOURCE_FILES || depth >= max_depth {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let Ok(relative) = path.strip_prefix(base) else {
                continue;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            if meta.is_dir() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') && !pattern.contains("/.") && !pattern.starts_with('.') {
                    continue;
                }
                if HEAVY_FOLDERS.contains(&name.as_str()) && !pattern.contains(name.as_str()) {
                    continue;
                }
                if skip == Some(path.as_path()) {
                    continue;
                }
                stack.push((path, depth + 1));
            } else if meta.is_file() && matcher.matches(&relative) {
                out.push(path);
                if out.len() >= MAX_INSTRUCTION_SOURCE_FILES {
                    return out;
                }
            }
        }
    }
    out
}

/// Folders that hold other people's code or build output: huge, and never where a
/// project keeps its instructions. A pattern that names one still reaches it.
const HEAVY_FOLDERS: &[&str] = &["node_modules", "target"];

/// The git root above `folder`, or `folder` itself outside any repository.
pub(super) fn project_root(folder: &Path) -> PathBuf {
    git_root(folder).unwrap_or_else(|_| folder.to_path_buf())
}

fn git_root(folder: &Path) -> Result<PathBuf, String> {
    for path in folder.ancestors().take(MAX_DEPTH) {
        match std::fs::symlink_metadata(path.join(".git")) {
            Ok(meta) if meta.is_dir() || meta.is_file() => return Ok(path.to_owned()),
            Ok(_) => return Err("The .git entry must be a regular file or folder.".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "Could not find the project boundary: {}.",
                    error.kind()
                ));
            }
        }
    }
    Ok(folder.to_owned())
}

fn read_instruction(path: &Path) -> Result<Option<String>, String> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "Could not inspect {}: {}.",
                path.display(),
                error.kind()
            ));
        }
    };
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(format!(
            "{} must be a regular instruction file, not a link or special file.",
            path.display()
        ));
    }
    let file = File::open(path).map_err(|_| format!("Could not read {}.", path.display()))?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| format!("Could not read {}.", path.display()))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(format!(
            "{} exceeds 64 KiB. Shorten this instruction file before opening the project.",
            path.display()
        ));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| format!("{} must contain UTF-8 text.", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherits_root_first_and_stops_at_the_nearest_git_boundary() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repo");
        let child = root.join("src");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir(&child).unwrap();
        std::fs::write(temp.path().join("AGENTS.md"), "Outside the repository").unwrap();
        std::fs::write(root.join("AGENTS.md"), "Root rules").unwrap();
        std::fs::write(root.join("CLAUDE.md"), "Root context").unwrap();
        std::fs::write(child.join("AGENTS.md"), "Local rules").unwrap();
        let project = read_project(child.to_str().unwrap(), &[]).unwrap();
        assert_eq!(
            project
                .files
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>(),
            ["AGENTS.md", "src/AGENTS.md"]
        );
        assert_eq!(project.files[0].text, "Root rules");
        assert_eq!(project.files[1].text, "Local rules");
        std::fs::create_dir(child.join(".git")).unwrap();
        let nested = read_project(child.to_str().unwrap(), &[]).unwrap();
        assert_eq!(nested.files.len(), 1);
        assert_eq!(nested.files[0].text, "Local rules");
    }

    #[test]
    fn a_worktree_git_file_is_a_boundary_and_no_git_reads_only_the_chosen_folder() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repo");
        let child = root.join("src");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(root.join("AGENTS.md"), "Root instructions").unwrap();
        std::fs::write(child.join("CLAUDE.md"), "Local instructions").unwrap();
        assert_eq!(
            read_project(child.to_str().unwrap(), &[])
                .unwrap()
                .files
                .len(),
            1
        );
        std::fs::write(root.join(".git"), "gitdir: ../main/.git/worktrees/feature").unwrap();
        let project = read_project(child.to_str().unwrap(), &[]).unwrap();
        assert_eq!(project.files.len(), 2);
        assert_eq!(project.files[0].path, "AGENTS.md");
    }

    #[test]
    fn invalid_text_and_oversized_instructions_are_errors_instead_of_silent_truncation() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("AGENTS.md");
        for (bytes, message) in [(vec![0xff], "UTF-8"), (vec![b'x'; 65 * 1024], "64 KiB")] {
            std::fs::write(&path, bytes).unwrap();
            assert!(
                read_project(temp.path().to_str().unwrap(), &[])
                    .err()
                    .unwrap()
                    .contains(message)
            );
        }
    }

    #[test]
    fn combined_instruction_limit_cannot_be_bypassed_with_many_small_files() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join(".git")).unwrap();
        let mut dir = temp.path().to_owned();
        for _ in 0..5 {
            std::fs::write(dir.join("AGENTS.md"), vec![b'x'; 64 * 1024]).unwrap();
            dir.push("child");
            std::fs::create_dir(&dir).unwrap();
        }
        assert!(
            read_project(dir.to_str().unwrap(), &[])
                .err()
                .unwrap()
                .contains("256 KiB")
        );
    }

    #[test]
    fn files_cannot_be_opened_as_projects() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("file");
        std::fs::write(&path, "content").unwrap();
        assert!(
            read_project(path.to_str().unwrap(), &[])
                .err()
                .unwrap()
                .contains("rather than a file")
        );
    }

    #[cfg(unix)]
    #[test]
    fn linked_and_special_instructions_are_refused_without_blocking() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("other.md");
        let path = temp.path().join("AGENTS.md");
        std::fs::write(&target, "External instructions").unwrap();
        symlink(target, &path).unwrap();
        assert!(read_project(temp.path().to_str().unwrap(), &[]).is_err());
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(read_project(temp.path().to_str().unwrap(), &[]).is_err());
    }

    #[test]
    fn a_wildcard_walk_skips_dependency_folders_and_stops_when_it_has_enough() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repo");
        let folder = root.join("apps/web");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        for dir in [
            "apps/web/docs",
            "node_modules/pkg",
            "apps/web/target/doc",
            "docs",
        ] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("docs/style.md"), "root style").unwrap();
        std::fs::write(folder.join("docs/api.md"), "web api").unwrap();
        std::fs::write(root.join("node_modules/pkg/README.md"), "someone else's").unwrap();
        std::fs::write(folder.join("target/doc/built.md"), "build output").unwrap();
        let read = |pattern: &str| -> Vec<String> {
            read_configured(&folder, &root, &[pattern.to_owned()], None)
                .into_iter()
                .map(|file| file.path)
                .collect()
        };
        // The session folder is walked once, not again from each folder above it,
        // and the same files are found.
        assert_eq!(read("**/*.md"), ["apps/web/docs/api.md", "docs/style.md"]);
        // A pattern that names a dependency folder still reaches it.
        assert_eq!(read("node_modules/**/*.md"), ["node_modules/pkg/README.md"]);
        // A walk already past its limit returns without visiting the rest.
        let many = root.join("many");
        std::fs::create_dir_all(&many).unwrap();
        for index in 0..MAX_INSTRUCTION_SOURCE_FILES * 3 {
            std::fs::write(many.join(format!("{index:04}.md")), "x").unwrap();
        }
        assert_eq!(
            matches_under(&many, "*.md", None).len(),
            MAX_INSTRUCTION_SOURCE_FILES
        );
        assert_eq!(
            matches_under(&root, "**/*.md", Some(many.as_path()))
                .iter()
                .filter(|path| path.starts_with(&many))
                .count(),
            0,
            "a folder the caller already walked is left out"
        );
    }

    #[test]
    fn a_wildcard_walk_is_reused_for_a_while_but_files_are_read_fresh() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repo");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/a.md"), "first words").unwrap();
        let sources = ["docs/*.md".to_owned()];
        let start = std::time::Instant::now();
        let read = |at: std::time::Instant| -> Vec<(String, String)> {
            read_found(&root, remembered_walk(&root, &root, &sources, None, at))
                .into_iter()
                .map(|file| (file.path, file.text))
                .collect()
        };
        assert_eq!(read(start), [("docs/a.md".into(), "first words".into())]);
        // A moment later: the folder is not walked again, so a new file is not
        // seen yet, but what a known file says is always read as it is now.
        std::fs::write(root.join("docs/a.md"), "new words").unwrap();
        std::fs::write(root.join("docs/b.md"), "second file").unwrap();
        let soon = start + std::time::Duration::from_secs(5);
        assert_eq!(read(soon), [("docs/a.md".into(), "new words".into())]);
        // A file that went away is simply not there.
        std::fs::remove_file(root.join("docs/a.md")).unwrap();
        assert_eq!(read(soon), []);
        // After the lifetime the folder is walked again.
        let later = start + WALK_LIFETIME + std::time::Duration::from_secs(1);
        assert_eq!(read(later), [("docs/b.md".into(), "second file".into())]);
        // Different patterns are a different walk, at once.
        let other = ["docs/b*.md".to_owned()];
        assert_eq!(
            remembered_walk(&root, &root, &other, None, soon),
            [root.join("docs/b.md")]
        );
        // A plain path is looked up every time.
        std::fs::write(root.join("docs/c.md"), "third").unwrap();
        let plain = ["docs/c.md".to_owned()];
        assert_eq!(
            remembered_walk(&root, &root, &plain, None, soon),
            [root.join("docs/c.md")]
        );
        std::fs::remove_file(root.join("docs/c.md")).unwrap();
        assert_eq!(
            remembered_walk(&root, &root, &plain, None, soon),
            [] as [PathBuf; 0]
        );
    }

    #[test]
    fn configured_sources_follow_opencodes_matching_rules() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repo");
        let folder = root.join("apps/web");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(folder.join("docs")).unwrap();
        std::fs::create_dir_all(root.join("docs/.hidden")).unwrap();
        std::fs::write(root.join("docs/style.md"), "root style").unwrap();
        std::fs::write(root.join("docs/.hidden/secret.md"), "hidden").unwrap();
        std::fs::write(folder.join("docs/api.md"), "web api").unwrap();
        std::fs::write(folder.join("notes.txt"), "not matched").unwrap();
        let home = temp.path().join("home");
        std::fs::create_dir_all(home.join("notes")).unwrap();
        std::fs::write(home.join("notes/team.md"), "team rules").unwrap();
        let absolute = temp.path().join("shared/RULES.md");
        std::fs::create_dir_all(absolute.parent().unwrap()).unwrap();
        std::fs::write(&absolute, "shared rules").unwrap();

        let files = read_configured(
            &folder,
            &root,
            &[
                "docs/*.md".to_owned(),
                "~/notes/*.md".to_owned(),
                absolute.to_string_lossy().into_owned(),
                "https://example.com/rules.md".to_owned(),
                "missing/*.md".to_owned(),
            ],
            Some(&home),
        );
        let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
        // Relative patterns match in the session folder and up to the root; dot folders
        // are skipped; home and absolute entries are read; the URL is not.
        assert!(paths.contains(&"apps/web/docs/api.md"), "{paths:?}");
        assert!(paths.contains(&"docs/style.md"), "{paths:?}");
        assert!(!paths.iter().any(|p| p.contains("secret")), "{paths:?}");
        assert!(
            paths.iter().any(|p| p.ends_with("notes/team.md")),
            "{paths:?}"
        );
        assert!(
            paths.iter().any(|p| p.ends_with("shared/RULES.md")),
            "{paths:?}"
        );
        assert_eq!(files.len(), 4, "{paths:?}");
        assert!(files.iter().any(|f| f.text == "team rules"));
    }
}
