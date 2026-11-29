//! Bounded project instructions, with git-root and worktree-aware inheritance.

use std::{
    fs::File,
    io::Read as _,
    path::{Path, PathBuf},
};

use sovra_core::code::ProjectInstruction;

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
}
