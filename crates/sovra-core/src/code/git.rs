//! Git for the Code tab: parsing `git` porcelain output and the rules for branch
//! names, commit messages and where worktrees live. Pure; the runtime runs `git`
//! (the CLI, never a linked library: its HTTPS transport pulls in OpenSSL).

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Files a status keeps; a huge untracked build folder must not flood the UI.
pub const MAX_STATUS_FILES: usize = 1000;
/// A commit message is a note, not a document.
pub const MAX_COMMIT_MESSAGE_BYTES: usize = 8 * 1024;
/// Branch names stay readable in a narrow sidebar.
pub const MAX_BRANCH_CHARS: usize = 100;
/// Linked worktrees live here, under the repository root. Sovra owns the folder and
/// ignores it from the inside, so the user's `.gitignore` is never touched.
pub const WORKTREES_DIR: &str = ".sovra/worktrees";

/// The state of one side (staged or unstaged) of a changed file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileState {
    Unchanged,
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Untracked,
    Conflicted,
}

impl FileState {
    fn from_code(code: char) -> Self {
        match code {
            'M' => Self::Modified,
            'A' => Self::Added,
            'D' => Self::Deleted,
            'R' => Self::Renamed,
            'C' => Self::Copied,
            'T' => Self::TypeChanged,
            'U' => Self::Conflicted,
            _ => Self::Unchanged,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitFile {
    /// Relative to the repository root, `/`-separated as git prints it.
    pub path: String,
    /// The path before a rename or copy.
    pub original: Option<String>,
    pub staged: FileState,
    pub unstaged: FileState,
}

/// One `git status` snapshot of a session's repository.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatus {
    /// An observed linked checkout root. This is only for display and never
    /// grants ownership of a worktree created outside Sovra.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_root: Option<String>,
    /// The checked-out branch; `None` when HEAD is detached.
    pub branch: Option<String>,
    /// The current commit; `None` before the first commit.
    pub commit: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<GitFile>,
    /// Only a preview of the changed files is listed.
    pub truncated: bool,
}

impl GitStatus {
    /// Parses `git status --porcelain=v2 --branch -z`.
    pub fn parse(output: &str) -> Self {
        let mut status = Self::default();
        let mut entries = output.split('\0').filter(|entry| !entry.is_empty());
        while let Some(entry) = entries.next() {
            if let Some(header) = entry.strip_prefix("# ") {
                status.header(header);
                continue;
            }
            let file = match entry.as_bytes().first() {
                Some(b'1') => changed(entry, 9, None),
                // A rename's original path is the next NUL-separated entry.
                Some(b'2') => changed(entry, 10, entries.next()),
                Some(b'u') => entry.splitn(11, ' ').nth(10).map(|path| GitFile {
                    path: path.to_owned(),
                    original: None,
                    staged: FileState::Conflicted,
                    unstaged: FileState::Conflicted,
                }),
                Some(b'?') => entry.get(2..).map(|path| GitFile {
                    path: path.to_owned(),
                    original: None,
                    staged: FileState::Unchanged,
                    unstaged: FileState::Untracked,
                }),
                _ => None,
            };
            if let Some(file) = file {
                if status.files.len() < MAX_STATUS_FILES {
                    status.files.push(file);
                } else {
                    status.truncated = true;
                    // An unresolved file may come after thousands of normal
                    // entries. Never let the display cap hide the conflict.
                    if file.staged == FileState::Conflicted
                        && let Some(last) = status.files.last_mut()
                        && last.staged != FileState::Conflicted
                    {
                        *last = file;
                    }
                }
            }
        }
        status
    }

    fn header(&mut self, header: &str) {
        let (key, value) = header.split_once(' ').unwrap_or((header, ""));
        match key {
            "branch.oid" => self.commit = (value != "(initial)").then(|| value.to_owned()),
            "branch.head" => self.branch = (value != "(detached)").then(|| value.to_owned()),
            "branch.upstream" => self.upstream = Some(value.to_owned()),
            "branch.ab" => {
                for part in value.split(' ') {
                    if let Some(n) = part.strip_prefix('+') {
                        self.ahead = n.parse().unwrap_or(0);
                    } else if let Some(n) = part.strip_prefix('-') {
                        self.behind = n.parse().unwrap_or(0);
                    }
                }
            }
            _ => {}
        }
    }

    /// Read the top, private Git directory and common Git directory from
    /// `rev-parse --path-format=absolute`. Reject ambiguous multi-line paths.
    pub fn identify_worktree(&mut self, paths: &str) {
        let mut lines = paths.lines();
        self.linked_root = match (lines.next(), lines.next(), lines.next(), lines.next()) {
            (Some(top), Some(private), Some(common), None)
                if !top.is_empty()
                    && !private.is_empty()
                    && !common.is_empty()
                    && private != common =>
            {
                Some(top.to_owned())
            }
            _ => None,
        };
    }

    /// Keep the checkout distinct from a named branch when HEAD is detached.
    pub(super) fn checkout_label(&self) -> String {
        let name = match (&self.branch, &self.commit) {
            (Some(name), _) => super::visible::visible(name).into_owned(),
            (None, Some(id)) => format!("Detached at {}", id.chars().take(8).collect::<String>()),
            (None, None) => "No branch".to_owned(),
        };
        if self.conflicted() {
            return format!("{name} · Changes clash");
        }
        match self.files.len() {
            0 => name,
            1 => format!("{name} · 1 unsaved file"),
            n if self.truncated => format!("{name} · {n}+ unsaved files"),
            n => format!("{name} · {n} unsaved files"),
        }
    }

    /// What this local snapshot knows about the upstream. Zero counts on
    /// their own cannot prove that the remote is current or even reachable.
    pub fn tracking_label(&self) -> Option<String> {
        let mut parts = vec![format!(
            "Tracking {}",
            super::visible::visible(self.upstream.as_deref()?)
        )];
        if self.ahead > 0 {
            parts.push(format!("{} ahead", self.ahead));
        }
        if self.behind > 0 {
            parts.push(format!("{} behind", self.behind));
        }
        Some(parts.join(" · "))
    }

    /// Whether there is anything to commit.
    pub fn dirty(&self) -> bool {
        !self.files.is_empty()
    }

    pub fn conflicted(&self) -> bool {
        self.files
            .iter()
            .any(|file| file.staged == FileState::Conflicted)
    }
}

/// An ordinary (`1`) or renamed (`2`) entry: `fields` space-separated fields, the
/// last being the path, which may itself contain spaces.
fn changed(entry: &str, fields: usize, original: Option<&str>) -> Option<GitFile> {
    let mut parts = entry.splitn(fields, ' ');
    let xy = parts.nth(1)?;
    let path = parts.last()?;
    let mut codes = xy.chars();
    Some(GitFile {
        path: path.to_owned(),
        original: original.map(str::to_owned),
        staged: FileState::from_code(codes.next()?),
        unstaged: FileState::from_code(codes.next()?),
    })
}

/// One entry of `git worktree list --porcelain -z`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitWorktree {
    pub path: String,
    pub commit: Option<String>,
    /// `None` for a detached or bare worktree.
    pub branch: Option<String>,
    pub locked: bool,
    pub prunable: bool,
}

impl GitWorktree {
    /// Parses `git worktree list --porcelain -z`: attribute entries, with an empty
    /// entry ending each worktree.
    pub fn parse_list(output: &str) -> Vec<Self> {
        let mut list = Vec::new();
        let mut current: Option<Self> = None;
        for entry in output.split('\0') {
            if entry.is_empty() {
                list.extend(current.take());
                continue;
            }
            let (key, value) = entry.split_once(' ').unwrap_or((entry, ""));
            if key == "worktree" {
                list.extend(current.take());
                current = Some(Self {
                    path: value.to_owned(),
                    ..Self::default()
                });
                continue;
            }
            let Some(tree) = current.as_mut() else {
                continue;
            };
            match key {
                "HEAD" => tree.commit = Some(value.to_owned()),
                "branch" => {
                    tree.branch = Some(
                        value
                            .strip_prefix("refs/heads/")
                            .unwrap_or(value)
                            .to_owned(),
                    );
                }
                "locked" => tree.locked = true,
                "prunable" => tree.prunable = true,
                _ => {}
            }
        }
        list.extend(current);
        list
    }
}

/// A new branch name, following `git check-ref-format --branch` plus a length bound.
/// Returns the trimmed name when it is valid.
pub fn valid_branch_name(name: &str) -> Option<String> {
    let name = name.trim();
    let bad_char = |ch: char| {
        ch.is_control()
            || ch.is_whitespace()
            || matches!(ch, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
    };
    // `.lock` in any case: on case-insensitive disks `x.LOCK` collides with git's locks.
    let bad_component = |part: &str| {
        part.is_empty()
            || part.starts_with('.')
            || Path::new(part)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("lock"))
    };
    let ok = !name.is_empty()
        && name.chars().count() <= MAX_BRANCH_CHARS
        && name != "@"
        && name != "HEAD"
        && !name.starts_with('-')
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && !name.chars().any(bad_char)
        && !name.split('/').any(bad_component);
    ok.then(|| name.to_owned())
}

/// The folder for a new worktree on `branch`: one level under [`WORKTREES_DIR`], with
/// the branch's `/` separators flattened so `feat/login` becomes `feat-login`.
pub fn worktree_folder(repository_root: &Path, branch: &str) -> std::path::PathBuf {
    repository_root
        .join(WORKTREES_DIR)
        .join(branch.replace('/', "-"))
}

/// A second folder for `branch`, beside `folder` (the one [`worktree_folder`] or
/// [`configured_worktree_folder`] gave), for when that one is taken. Flattening
/// `/` to `-` gives `feat/login` and `feat-login` the same folder; this name ends
/// in a few characters taken from the exact branch name, so the two differ.
pub fn alternative_worktree_folder(folder: &Path, branch: &str) -> std::path::PathBuf {
    use sha2::{Digest as _, Sha256};
    let digest = Sha256::digest(branch.as_bytes());
    let tag = digest[..4].iter().fold(String::new(), |mut tag, byte| {
        use std::fmt::Write as _;
        // Writing to a `String` cannot fail.
        let _ = write!(tag, "{byte:02x}");
        tag
    });
    let name = folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    folder.with_file_name(format!("{name}-{tag}"))
}

/// Resolves a configured worktree parent relative to the main repository or home.
/// Git metadata is never a workspace destination, even through a relative path.
pub fn configured_worktree_folder(
    repository_root: &Path,
    branch: &str,
    directory: Option<&str>,
    home: Option<&Path>,
) -> Result<std::path::PathBuf, String> {
    let branch = valid_branch_name(branch).ok_or("That isn't a valid branch name.")?;
    let Some(directory) = directory else {
        return Ok(worktree_folder(repository_root, &branch));
    };
    if directory.trim().is_empty()
        || directory.len() > 16_384
        || directory.chars().any(char::is_control)
    {
        return Err(
            "worktree.directory must be a non-empty folder path without control characters.".into(),
        );
    }
    let parent = if let Some(relative) = directory.strip_prefix("~/") {
        home.ok_or("The home folder is unavailable for worktree.directory.")?
            .join(relative)
    } else {
        repository_root.join(directory)
    };
    if parent
        .components()
        .any(|component| component.as_os_str().eq_ignore_ascii_case(".git"))
    {
        return Err("A worktree cannot be created inside Git metadata.".into());
    }
    Ok(parent.join(branch.replace('/', "-")))
}

/// Saved ownership must identify a real absolute subtree, never the filesystem
/// root or a path containing unresolved traversal components.
pub fn valid_worktree_root(folder: &str, root: &str) -> bool {
    let path = Path::new(root);
    !root.is_empty()
        && root.len() <= 16_384
        && !root.chars().any(char::is_control)
        && path.is_absolute()
        && path.file_name().is_some()
        && !path.components().any(|part| {
            matches!(
                part,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
        && Path::new(folder).starts_with(path)
}

/// The Sovra-made worktree containing `folder`, as `(main repository, worktree)`:
/// the folder directly under [`WORKTREES_DIR`] and the repository that owns it.
pub fn sovra_worktree(folder: &Path) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let mut current = folder;
    while let Some(parent) = current.parent() {
        if parent.ends_with(WORKTREES_DIR) {
            let main = parent.parent()?.parent()?;
            return Some((main.to_path_buf(), current.to_path_buf()));
        }
        current = parent;
    }
    None
}

/// A commit message as typed: trimmed, non-empty, bounded and free of NUL bytes
/// (which git cannot store).
pub fn valid_commit_message(message: &str) -> Option<String> {
    let message = message.trim();
    (!message.is_empty() && message.len() <= MAX_COMMIT_MESSAGE_BYTES && !message.contains('\0'))
        .then(|| message.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branches_that_flatten_to_one_folder_have_distinct_second_choices() {
        let root = Path::new("/repo");
        let slash = worktree_folder(root, "feat/login");
        let dash = worktree_folder(root, "feat-login");
        assert_eq!(slash, dash, "the plain folders collide");
        let slash_other = alternative_worktree_folder(&slash, "feat/login");
        let dash_other = alternative_worktree_folder(&dash, "feat-login");
        assert_ne!(slash_other, dash_other);
        assert_ne!(slash_other, slash);
        assert_eq!(slash_other.parent(), slash.parent());
        let name = slash_other
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(name.starts_with("feat-login-") && name.len() == "feat-login-".len() + 8);
        assert_eq!(
            slash_other,
            alternative_worktree_folder(&slash, "feat/login")
        );
    }

    #[test]
    fn worktree_configuration_resolves_local_and_home_paths_without_git_metadata() {
        let root = Path::new(if cfg!(windows) { "C:/repo" } else { "/repo" });
        let home = Path::new(if cfg!(windows) { "C:/home" } else { "/home" });
        assert_eq!(
            configured_worktree_folder(root, "feat/a", Some("branches"), Some(home)).unwrap(),
            root.join("branches/feat-a")
        );
        assert_eq!(
            configured_worktree_folder(root, "feat/a", Some("~/branches"), Some(home)).unwrap(),
            home.join("branches/feat-a")
        );
        assert_eq!(
            configured_worktree_folder(root, "feat/a", Some(home.to_str().unwrap()), None).unwrap(),
            home.join("feat-a")
        );
        assert!(configured_worktree_folder(root, "feat/a", Some("~/branches"), None).is_err());
        for directory in [
            "",
            "branches\nother",
            ".git/worktrees",
            "x/../.git/worktrees",
        ] {
            assert!(
                configured_worktree_folder(root, "feat/a", Some(directory), Some(home)).is_err()
            );
        }
        let tree = root.join("branches/feat-a");
        assert!(valid_worktree_root(
            tree.join("src").to_str().unwrap(),
            tree.to_str().unwrap()
        ));
        assert!(!valid_worktree_root(
            root.to_str().unwrap(),
            tree.to_str().unwrap()
        ));
        assert!(!valid_worktree_root("relative/tree", "relative"));
        assert!(!valid_worktree_root("/repo/../tree/file", "/repo/../tree"));
    }

    #[test]
    fn status_reads_branch_tracking_and_every_kind_of_change() {
        let output = [
            "# branch.oid 1234abcd",
            "# branch.head feat/login",
            "# branch.upstream origin/feat/login",
            "# branch.ab +2 -1",
            "1 .M N... 100644 100644 100644 aaa bbb src/main.rs",
            "1 A. N... 000000 100644 100644 000 ccc docs/new file.md",
            "2 R. N... 100644 100644 100644 ddd ddd R100 src/renamed.rs",
            "src/old.rs",
            "u UU N... 100644 100644 100644 100644 e f g src/conflict.rs",
            "? notes with spaces.txt",
            "! target",
            "",
        ]
        .join("\0");
        let status = GitStatus::parse(&output);
        assert_eq!(status.branch.as_deref(), Some("feat/login"));
        assert_eq!(status.commit.as_deref(), Some("1234abcd"));
        assert_eq!(status.upstream.as_deref(), Some("origin/feat/login"));
        assert_eq!((status.ahead, status.behind), (2, 1));
        assert_eq!(
            status.tracking_label().as_deref(),
            Some("Tracking origin/feat/login · 2 ahead · 1 behind")
        );
        let summary: Vec<_> = status
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.original.as_deref(), f.staged, f.unstaged))
            .collect();
        assert_eq!(
            summary,
            [
                (
                    "src/main.rs",
                    None,
                    FileState::Unchanged,
                    FileState::Modified
                ),
                (
                    "docs/new file.md",
                    None,
                    FileState::Added,
                    FileState::Unchanged
                ),
                (
                    "src/renamed.rs",
                    Some("src/old.rs"),
                    FileState::Renamed,
                    FileState::Unchanged
                ),
                (
                    "src/conflict.rs",
                    None,
                    FileState::Conflicted,
                    FileState::Conflicted
                ),
                (
                    "notes with spaces.txt",
                    None,
                    FileState::Unchanged,
                    FileState::Untracked
                ),
            ]
        );
        assert!(status.dirty() && status.conflicted() && !status.truncated);
    }

    #[test]
    fn a_new_repository_and_a_detached_head_have_no_branch_or_commit() {
        let unborn = GitStatus::parse("# branch.oid (initial)\0# branch.head main\0");
        assert_eq!(
            (unborn.branch.as_deref(), unborn.commit.as_deref()),
            (Some("main"), None)
        );
        assert!(!unborn.dirty());
        let detached = GitStatus::parse("# branch.oid abc\0# branch.head (detached)\0");
        assert_eq!(detached.branch, None);
        assert_eq!(detached.upstream, None);
        assert_eq!(detached.tracking_label(), None);
    }

    #[test]
    fn ambiguous_or_main_checkouts_have_no_linked_root() {
        let mut status = GitStatus::default();
        status.identify_worktree("/repo\n/repo/.git\n/repo/.git\n");
        assert!(status.linked_root.is_none());
        status.identify_worktree("/repo\nbad\n/meta/private\n/meta\n");
        assert!(status.linked_root.is_none());
    }

    #[test]
    fn huge_statuses_are_bounded_but_flagged() {
        let mut output = (0..MAX_STATUS_FILES + 5).fold(String::new(), |mut output, i| {
            output.push_str("? file");
            output.push_str(&i.to_string());
            output.push('\0');
            output
        });
        let status = GitStatus::parse(&output);
        assert_eq!(status.files.len(), MAX_STATUS_FILES);
        assert!(status.truncated);
        output.push_str("u UU N... 100644 100644 100644 100644 aaa bbb ccc needs resolution\0");
        let status = GitStatus::parse(&output);
        assert_eq!(status.files.len(), MAX_STATUS_FILES);
        assert!(status.truncated && status.conflicted());
    }

    #[test]
    fn worktree_lists_read_branches_detached_heads_and_flags() {
        let output = [
            "worktree /repo",
            "HEAD abc",
            "branch refs/heads/main",
            "",
            "worktree /repo/.sovra/worktrees/feat-login",
            "HEAD def",
            "branch refs/heads/feat/login",
            "locked",
            "",
            "worktree /tmp/old",
            "HEAD 123",
            "detached",
            "prunable gitdir file points to non-existent location",
            "",
        ]
        .join("\0");
        let list = GitWorktree::parse_list(&output);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].branch.as_deref(), Some("main"));
        assert_eq!(list[1].branch.as_deref(), Some("feat/login"));
        assert!(list[1].locked && !list[1].prunable);
        assert_eq!((list[2].branch.as_deref(), list[2].prunable), (None, true));
    }

    #[test]
    fn branch_names_follow_git_rules() {
        for good in [
            "main",
            "feat/login",
            "fix-42",
            "release/1.2.3",
            "  trimmed  ",
        ] {
            assert!(valid_branch_name(good).is_some(), "{good}");
        }
        for bad in [
            "",
            "-flag",
            "has space",
            "a..b",
            "a//b",
            "/lead",
            "trail/",
            "end.",
            ".hidden",
            "x/.hidden",
            "x.lock",
            "a~b",
            "a^b",
            "a:b",
            "a?b",
            "a*b",
            "a[b",
            "a\\b",
            "@",
            "a@{b",
            "HEAD",
            "x.LOCK",
            "tab\tname",
        ] {
            assert!(valid_branch_name(bad).is_none(), "{bad:?}");
        }
        assert!(valid_branch_name(&"x".repeat(MAX_BRANCH_CHARS + 1)).is_none());
    }

    #[test]
    fn worktrees_live_one_level_under_the_sovra_folder() {
        let folder = worktree_folder(Path::new("/repo"), "feat/login");
        assert_eq!(folder, Path::new("/repo/.sovra/worktrees/feat-login"));
    }

    #[test]
    fn only_folders_inside_a_sovra_worktree_belong_to_one() {
        let (main, tree) =
            sovra_worktree(Path::new("/repo/.sovra/worktrees/feat-a/app/src")).expect("inside");
        assert_eq!(main, Path::new("/repo"));
        assert_eq!(tree, Path::new("/repo/.sovra/worktrees/feat-a"));
        assert!(sovra_worktree(Path::new("/repo/.sovra/worktrees")).is_none());
        assert!(sovra_worktree(Path::new("/repo/app")).is_none());
        assert!(sovra_worktree(Path::new("/repo/worktrees/feat-a")).is_none());
    }

    #[test]
    fn commit_messages_are_trimmed_bounded_and_nul_free() {
        assert_eq!(
            valid_commit_message("  Fix login \n").as_deref(),
            Some("Fix login")
        );
        assert!(valid_commit_message("   ").is_none());
        assert!(valid_commit_message("a\0b").is_none());
        assert!(valid_commit_message(&"x".repeat(MAX_COMMIT_MESSAGE_BYTES + 1)).is_none());
    }
}

/// Most files one review lists.
pub const MAX_REVIEW_FILES: usize = 200;

/// What a review may compare with: a branch, tag or commit name, never an option
/// for git (`-…`) and never more than one word.
pub fn valid_review_base(base: &str) -> Option<String> {
    let base = base.trim();
    (!base.is_empty()
        && base.len() <= MAX_BRANCH_CHARS
        && !base.starts_with('-')
        && !base.contains("..")
        && base.chars().all(|ch| {
            ch.is_alphanumeric() || matches!(ch, '-' | '_' | '/' | '.' | '~' | '^' | '@')
        }))
    .then(|| base.to_owned())
}

/// `git diff --name-status -z` output as `(status letter, path)` pairs.
pub fn parse_name_status(output: &str) -> Vec<(char, String)> {
    let mut fields = output.split('\0').filter(|field| !field.is_empty());
    let mut found = Vec::new();
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        if let Some(letter) = status.chars().next() {
            found.push((letter, path.to_owned()));
        }
    }
    found
}

#[cfg(test)]
mod review_tests {
    use super::{parse_name_status, valid_review_base};

    #[test]
    fn review_bases_and_name_status() {
        assert_eq!(valid_review_base(" main "), Some("main".into()));
        assert_eq!(valid_review_base("HEAD~3"), Some("HEAD~3".into()));
        assert_eq!(valid_review_base("--output=x"), None);
        assert_eq!(valid_review_base("a b"), None);
        assert_eq!(valid_review_base("a..b"), None);
        assert_eq!(
            parse_name_status("M\0src/lib.rs\0A\0new file.txt\0D\0old.rs\0"),
            [
                ('M', "src/lib.rs".to_owned()),
                ('A', "new file.txt".to_owned()),
                ('D', "old.rs".to_owned())
            ]
        );
    }
}
