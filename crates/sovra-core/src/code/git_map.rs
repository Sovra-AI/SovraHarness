//! A project's local branches and the folders where they are checked out.
//! Git's worktree list is authoritative even for linked checkouts without agents.
//! Paths from that listing are for display and matching, never permission to read.

use std::collections::BTreeMap;

use super::{FileState, GitStatus, GitWorktree, projects, visible::visible_start};

/// The map is a small, local snapshot, even in repositories with many years of history.
pub const HISTORY_LIMIT: usize = 16;
const FILE_PREVIEW: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub project: String,
    pub request: u64,
    /// None means this folder is outside Git.
    pub result: Result<Option<Repository>, String>,
}

/// The first row is the checkout containing the selected folder. All worktrees
/// come before the branches which have no checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub rows: Vec<BranchRow>,
    pub worktrees: usize,
    pub branches: usize,
    /// The selected checkout's own commits, children before parents. Empty
    /// when the checkout has no commits or Git could not read its history.
    pub history: Vec<Commit>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// Graph edges use full object names. Only presentation may shorten these.
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub date: String,
    pub subject: String,
}

/// A comparison with the upstream ref stored on this computer. Even equal
/// tips do not tell us what is currently on a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tracking {
    pub upstream: String,
    pub kind: TrackingKind,
    pub ahead: u32,
    pub behind: u32,
    pub gone: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackingKind {
    /// A remote branch that the reviewed pull flow can fetch directly.
    Remote,
    Local,
    /// A custom mapping can still be compared using Git's local records.
    Other,
}

/// Both the branch map and the separate review must agree on the exact ref
/// a pull may update. Its local copy may be missing until the next fetch.
pub fn pull_upstream<'a>(upstream: &'a str, remote: &str, remote_ref: &str) -> Option<&'a str> {
    let tracking = upstream.strip_prefix("refs/remotes/")?;
    let branch = remote_ref.strip_prefix("refs/heads/")?;
    (!remote.is_empty()
        && !remote.starts_with('-')
        && remote != "."
        && tracking.len() <= 1024
        && tracking.strip_prefix(remote)?.strip_prefix('/')? == branch)
        .then_some(tracking)
}

impl Tracking {
    /// The runtime requests Git's "track,nobracket" under the C locale.
    fn parse(upstream: &str, remote: &str, remote_ref: &str, value: &str) -> Option<Self> {
        if upstream.is_empty() {
            return None;
        }
        let (upstream, kind) = if let Some(name) = pull_upstream(upstream, remote, remote_ref) {
            (name, TrackingKind::Remote)
        } else if remote == "."
            && let Some(name) = upstream.strip_prefix("refs/heads/")
        {
            (name, TrackingKind::Local)
        } else {
            (upstream, TrackingKind::Other)
        };
        let mut result = Self {
            upstream: upstream.to_owned(),
            kind,
            ahead: 0,
            behind: 0,
            gone: value == "gone",
        };
        if !result.gone && !value.is_empty() {
            for part in value.split(", ") {
                let (key, count) = part.split_once(' ')?;
                match key {
                    "ahead" => result.ahead = count.parse().ok()?,
                    "behind" => result.behind = count.parse().ok()?,
                    _ => return None,
                }
            }
        }
        Some(result)
    }
}

/// A branch may be checked out in more than one worktree. Each folder gets
/// its own row and local changes. A detached checkout has no branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchRow {
    pub worktree: Option<GitWorktree>,
    pub branch: Option<String>,
    pub commit: Option<String>,
    pub subject: String,
    pub tracking: Option<Tracking>,
    pub changes: Option<String>,
    /// Checked for previously opened folders only. Avoid reserving space for a
    /// full status on each of up to ten thousand branches without a checkout.
    pub status: Option<Box<GitStatus>>,
}

fn tip(commit: &str) -> Option<String> {
    (!commit.is_empty() && !commit.bytes().all(|byte| byte == b'0')).then(|| commit.to_owned())
}

fn caption(text: &str, limit: usize) -> String {
    let (mut shown, hidden) = visible_start(text, limit);
    if hidden > 0 {
        shown.push('…');
    }
    shown
}

/// Parse a bounded Git log anchored to the exact tip being shown.
/// Used both for the current branch and for the incoming side of a merge.
pub fn history(log: &str, head: &str) -> Option<Vec<Commit>> {
    let valid = |id: &str| {
        matches!(id.len(), 40 | 64)
            && id.len() == head.len()
            && id.bytes().all(|b| b.is_ascii_hexdigit())
    };
    let mut fields = log.strip_suffix('\0')?.split('\0');
    let mut entries: Vec<Commit> = Vec::new();
    while let Some(id) = fields.next() {
        // Ignore a raced or incomplete response. Each entry must be the
        // requested tip or a parent named by one of the earlier entries.
        if entries.len() == HISTORY_LIMIT
            || !valid(id)
            || entries.iter().any(|commit| commit.id == id)
            || (entries.is_empty() && id != head)
            || (!entries.is_empty() && !entries.iter().flat_map(|c| &c.parents).any(|p| p == id))
        {
            return None;
        }
        let mut parents = Vec::new();
        for parent in fields.next()?.split_ascii_whitespace() {
            if parents.len() >= 64
                || !valid(parent)
                || id == parent
                || entries.iter().any(|commit| commit.id == parent)
            {
                return None;
            }
            parents.push(parent.to_owned());
        }
        entries.push(Commit {
            id: id.to_owned(),
            parents,
            author: caption(fields.next()?, 100),
            date: caption(fields.next()?, 50),
            subject: caption(fields.next()?, 300),
        });
    }
    Some(entries)
}

impl Repository {
    /// Read the NUL-separated worktree records and the fields of for-each-ref.
    /// A repeat branch is legal in worktrees; keep it there and omit it from
    /// the list of unused branches. Unborn branches only occur in worktrees.
    pub fn parse(root: &str, listing: &str, refs: &str) -> Result<Self, String> {
        let mut trees = GitWorktree::parse_list(listing);
        let worktrees = trees.len();
        if worktrees > 512 {
            return Err("This repository has too many worktrees to display.".to_owned());
        }
        let mut named = BTreeMap::new();
        for line in refs.lines() {
            let mut fields = line.splitn(7, '\0');
            let [
                Some(name),
                Some(commit),
                Some(upstream),
                Some(remote),
                Some(remote_ref),
                Some(tracking),
                Some(subject),
            ] = std::array::from_fn(|_| fields.next())
            else {
                return Err("Git returned an incomplete branch list. Try refreshing.".to_owned());
            };
            if named.len() >= 10_000 {
                return Err("This repository has too many branches to display.".to_owned());
            }
            named.insert(
                name,
                BranchRow {
                    worktree: None,
                    branch: Some(name.to_owned()),
                    commit: tip(commit),
                    subject: caption(subject, 300),
                    tracking: Tracking::parse(upstream, remote, remote_ref, tracking),
                    changes: None,
                    status: None,
                },
            );
        }
        let Some(current) = trees
            .iter()
            .position(|tree| projects::same(&tree.path, root))
        else {
            return Err("The project’s worktree changed. Refresh to check again.".to_owned());
        };
        // Preserve the order of the other trees, including the main checkout.
        trees[..=current].rotate_right(1);
        let mut rows = Vec::new();
        let mut checked = std::collections::BTreeSet::new();
        let branches = named.len();
        for tree in trees {
            let commit = tree.commit.as_deref().and_then(tip);
            let row = tree.branch.as_ref().and_then(|name| {
                checked.insert(name.clone());
                named
                    .get(name.as_str())
                    .filter(|branch| branch.commit == commit)
            });
            rows.push(BranchRow {
                branch: tree.branch.clone(),
                subject: row.map(|branch| branch.subject.clone()).unwrap_or_default(),
                tracking: row.and_then(|branch| branch.tracking.clone()),
                commit,
                worktree: Some(tree),
                changes: None,
                status: None,
            });
        }
        rows.extend(
            named
                .into_iter()
                .filter_map(|(name, row)| (!checked.contains(name)).then_some(row)),
        );
        Ok(Self {
            rows,
            worktrees,
            branches,
            history: Vec::new(),
        })
    }

    /// Reads the NUL-separated ID, parents, author, date and subject of each
    /// commit. A missing graph must not hide an otherwise usable branch list.
    pub fn set_history(&mut self, log: &str) {
        self.history = self
            .rows
            .first()
            .and_then(|row| row.commit.as_deref())
            .and_then(|head| history(log, head))
            .unwrap_or_default();
        if let Some(row) = self.rows.first_mut()
            && row.branch.is_none()
        {
            row.subject = self
                .history
                .first()
                .map(|commit| commit.subject.clone())
                .unwrap_or_default();
        }
    }
}

impl BranchRow {
    /// Attach a summary only where the status still describes the same checkout.
    pub fn set_status(&mut self, mut status: GitStatus) {
        if self.branch != status.branch || self.commit != status.commit {
            self.changes = Some("Checkout changed · Refresh".to_owned());
            self.status = None;
            return;
        }
        let description = if status.conflicted() {
            "Conflicts to resolve".to_owned()
        } else {
            match status.files.len() {
                0 => "Clean".to_owned(),
                1 => "1 changed file".to_owned(),
                n if status.truncated => format!("{n}+ changed files"),
                n => format!("{n} changed files"),
            }
        };
        self.changes = Some(description);
        if status.files.len() > FILE_PREVIEW {
            status.truncated = true;
            if let Some(conflict) = status
                .files
                .iter()
                .position(|f| f.staged == FileState::Conflicted)
                && conflict >= FILE_PREVIEW
            {
                status.files.swap(FILE_PREVIEW - 1, conflict);
            }
            status.files.truncate(FILE_PREVIEW);
            status.files.shrink_to_fit();
        }
        self.status = Some(Box::new(status));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_checkout_first_and_every_other_branch_once() {
        let listing = "worktree /primary\0HEAD fff\0branch refs/heads/main\0\0worktree /other folder\0HEAD def\0branch refs/heads/try/this\0locked reason\0\0worktree /gone\0HEAD abc\0detached\0prunable reason\0\0";
        let refs = "main\0fff\0refs/remotes/origin/main\0origin\0refs/heads/main\0ahead 3\0First\ntry/this\0def\0\0\0\0\0Next\nunused\0cde\0\0\0\0\0Check\u{202e}me\n";
        let map = Repository::parse("/other folder", listing, refs).unwrap();
        assert_eq!((map.worktrees, map.branches, map.rows.len()), (3, 3, 4));
        assert_eq!(map.rows[0].subject, "Next");
        assert!(map.rows[0].worktree.as_ref().unwrap().locked);
        assert_eq!(
            map.rows[1].tracking,
            Some(Tracking {
                upstream: "origin/main".to_owned(),
                kind: TrackingKind::Remote,
                ahead: 3,
                behind: 0,
                gone: false,
            })
        );
        assert!(map.rows[2].worktree.as_ref().unwrap().prunable);
        assert!(map.rows[2].branch.is_none());
        assert!(map.rows[3].worktree.is_none());
        assert_eq!(map.rows[3].subject, "Check\\u{202E}me");
        assert!(Repository::parse("/absent", listing, refs).is_err());
        assert!(Repository::parse("/primary", listing, "partial").is_err());
    }

    #[test]
    fn late_results_cannot_replace_a_newer_project() {
        use crate::code::{CodeEvent, CodeState};
        let mut state = CodeState::default();
        for (request, project) in [(2, "/next"), (1, "/first")] {
            state.apply(&CodeEvent::GitMap(std::sync::Arc::new(Report {
                project: project.to_owned(),
                request,
                result: Ok(None),
            })));
        }
        assert_eq!(state.git_map.as_ref().unwrap().project, "/next");
    }

    #[test]
    fn unborn_checkout_and_concurrent_branch_change() {
        let mut map = Repository::parse(
            "/garden",
            "worktree /garden\0HEAD 0000\0branch refs/heads/main\0\0",
            "",
        )
        .unwrap();
        let row = &mut map.rows[0];
        assert!(row.commit.is_none());
        row.set_status(GitStatus::parse("# branch.head main\0? new file\0"));
        assert_eq!(row.changes.as_deref(), Some("1 changed file"));
        assert_eq!(row.status.as_ref().unwrap().files[0].path, "new file");
        row.set_status(GitStatus::parse("# branch.head different\0"));
        assert_eq!(row.changes.as_deref(), Some("Checkout changed · Refresh"));
        assert!(row.status.is_none());
    }

    #[test]
    fn local_tracking_distinguishes_equal_diverged_missing_and_unknown() {
        let tracking = |value| {
            Tracking::parse(
                "refs/remotes/origin/topic",
                "origin",
                "refs/heads/topic",
                value,
            )
            .unwrap()
        };
        assert_eq!(tracking("").ahead, 0);
        assert!(!tracking("").gone);
        assert!(tracking("gone").gone);
        assert_eq!(tracking("behind 12").behind, 12);
        let both = tracking("ahead 4, behind 1");
        assert_eq!((both.ahead, both.behind), (4, 1));
        assert!(Tracking::parse("", "", "", "").is_none());
        assert!(
            Tracking::parse("refs/heads/topic", ".", "refs/heads/topic", "not counted").is_none()
        );
    }

    #[test]
    fn only_a_matching_remote_branch_can_supply_a_pull() {
        let from = "refs/heads/feat/one";
        let upstream = "refs/remotes/origin/feat/one";
        assert_eq!(
            pull_upstream(upstream, "origin", from),
            Some("origin/feat/one")
        );
        let local = Tracking::parse(from, ".", from, "ahead 3").unwrap();
        assert_eq!(local.kind, TrackingKind::Local);
        assert_eq!(local.upstream, "feat/one");
        for (name, reference) in [
            ("origin", "refs/heads/other"),
            ("fork", from),
            ("origin", "refs/tags/feat/one"),
            (".", from),
        ] {
            let record = Tracking::parse(upstream, name, reference, "").unwrap();
            assert_eq!(record.kind, TrackingKind::Other);
        }
    }

    #[test]
    fn a_changed_checkout_cannot_borrow_files_or_tracking_even_on_an_equal_short_id() {
        let old = "a".repeat(40);
        let new = format!("aaaaaaaa{}", "b".repeat(32));
        let mut map = Repository::parse(
            "/repo",
            &format!("worktree /repo\0HEAD {old}\0branch refs/heads/main\0\0"),
            &format!("main\0{new}\0refs/remotes/origin/main\0origin\0refs/heads/main\0behind 2\0Unrelated\n"),
        )
        .unwrap();
        let row = &mut map.rows[0];
        assert!(row.tracking.is_none() && row.subject.is_empty());
        row.set_status(GitStatus::parse(&format!(
            "# branch.head main\0# branch.oid {new}\0? other\0"
        )));
        assert!(row.status.is_none());
        assert_eq!(row.changes.as_deref(), Some("Checkout changed · Refresh"));
    }

    #[test]
    fn file_previews_keep_total_count_and_give_conflicts_priority() {
        let mut map =
            Repository::parse("/repo", "worktree /repo\0HEAD aaa\0detached\0\0", "").unwrap();
        let row = &mut map.rows[0];
        let mut input = "# branch.oid aaa\0# branch.head (detached)\0".to_owned();
        input.push_str(&"? file\0".repeat(101));
        row.set_status(GitStatus::parse(&input));
        assert_eq!(row.changes.as_deref(), Some("101 changed files"));
        assert_eq!(row.status.as_ref().unwrap().files.len(), 100);
        input.push_str("u UU N... 100644 100644 100644 100644 aaa bbb ccc conflict\0");
        row.set_status(GitStatus::parse(&input));
        let preview = row.status.as_ref().unwrap();
        assert!(preview.truncated && preview.conflicted());
        assert_eq!(preview.files.len(), 100);
        assert_eq!(row.changes.as_deref(), Some("Conflicts to resolve"));
    }

    #[test]
    fn a_merge_keeps_both_parents_and_omits_malformed_or_stale_history() {
        for size in [40, 64] {
            let merge = "a".repeat(size);
            let first = "b".repeat(size);
            let second = "c".repeat(size);
            let mut map = Repository::parse(
                "/repo",
                &format!("worktree /repo\0HEAD {merge}\0detached\0\0"),
                "",
            )
            .unwrap();
            let tip = format!("{merge}\0{first} {second}\0Name\u{202E}\0date\0Merge\u{202E}\0");
            let older = format!("{second}\0{first}\0Person\0date\0Other\0");
            let initial = format!("{first}\0\0Person\0date\0\0");
            map.set_history(&format!("{tip}{older}{initial}"));
            assert_eq!(map.history.len(), 3);
            assert_eq!(map.history[0].parents, [first.as_str(), second.as_str()]);
            assert_eq!(map.history[0].author, "Name\\u{202E}");
            assert_eq!(map.history[0].subject, "Merge\\u{202E}");
            assert_eq!(map.history[2].parents, Vec::<String>::new());
            assert_eq!(map.history[2].subject, "");
            map.set_history(&tip);
            assert_eq!(map.history.len(), 1, "parents outside the window are valid");
            map.set_history(&older);
            assert!(
                map.history.is_empty(),
                "a different tip must not be attached"
            );
            for bad in [
                format!("{tip}partial"),
                format!("{tip}{tip}"),
                format!("{tip}{initial}{older}"),
            ] {
                map.set_history(&bad);
                assert_eq!(map.history.len(), 0);
            }
        }
    }
}
