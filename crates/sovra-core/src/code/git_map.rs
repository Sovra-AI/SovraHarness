//! A project's local branches and the folders where they are checked out.
//! Git's worktree list is authoritative even for linked checkouts without agents.
//! Paths from that listing are for display and matching, never permission to read.

use std::collections::BTreeMap;

use super::{GitStatus, GitWorktree, projects, visible::visible_start};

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
}

/// A branch may be checked out in more than one worktree. Each folder gets
/// its own row and local changes. A detached checkout has no branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchRow {
    pub worktree: Option<GitWorktree>,
    pub branch: Option<String>,
    pub commit: Option<String>,
    pub subject: String,
    pub tracking: Option<String>,
    pub changes: Option<String>,
}

fn tip(commit: &str) -> Option<String> {
    (!commit.is_empty() && !commit.bytes().all(|byte| byte == b'0'))
        .then(|| commit.chars().take(8).collect())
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
            let mut fields = line.splitn(5, '\0');
            let (Some(name), Some(commit), Some(upstream), Some(tracking), Some(subject)) = (
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
            ) else {
                return Err("Git returned an incomplete branch list. Try refreshing.".to_owned());
            };
            if named.len() >= 10_000 {
                return Err("This repository has too many branches to display.".to_owned());
            }
            let tracking = (!upstream.is_empty()).then(|| {
                if tracking.is_empty() {
                    upstream.to_owned()
                } else {
                    format!("{upstream} · {tracking}")
                }
            });
            let (mut subject, hidden) = visible_start(subject, 300);
            if hidden > 0 {
                subject.push('…');
            }
            named.insert(
                name,
                BranchRow {
                    worktree: None,
                    branch: Some(name.to_owned()),
                    commit: tip(commit),
                    subject,
                    tracking,
                    changes: None,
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
                named.get(name.as_str())
            });
            rows.push(BranchRow {
                branch: tree.branch.clone(),
                subject: row
                    .filter(|branch| branch.commit == commit)
                    .map(|branch| branch.subject.clone())
                    .unwrap_or_default(),
                tracking: row.and_then(|branch| branch.tracking.clone()),
                commit,
                worktree: Some(tree),
                changes: None,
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
        })
    }
}

impl BranchRow {
    /// Attach a summary only where the status still describes the same checkout.
    pub fn set_status(&mut self, status: &GitStatus) {
        let description = if self.branch != status.branch
            || self.commit != status.commit.as_deref().and_then(tip)
        {
            "Checkout changed · Refresh".to_owned()
        } else if status.conflicted() {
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_checkout_first_and_every_other_branch_once() {
        let listing = "worktree /primary\0HEAD fff\0branch refs/heads/main\0\0worktree /other folder\0HEAD def\0branch refs/heads/try/this\0locked reason\0\0worktree /gone\0HEAD abc\0detached\0prunable reason\0\0";
        let refs = "main\0fff\0origin/main\0ahead 3\0First\ntry/this\0def\0\0\0Next\nunused\0cde\0\0\0Check\u{202e}me\n";
        let map = Repository::parse("/other folder", listing, refs).unwrap();
        assert_eq!((map.worktrees, map.branches, map.rows.len()), (3, 3, 4));
        assert_eq!(map.rows[0].subject, "Next");
        assert!(map.rows[0].worktree.as_ref().unwrap().locked);
        assert_eq!(
            map.rows[1].tracking.as_deref(),
            Some("origin/main · ahead 3")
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
        row.set_status(&GitStatus::parse("# branch.head main\0? new file\0"));
        assert_eq!(row.changes.as_deref(), Some("1 changed file"));
        row.set_status(&GitStatus::parse("# branch.head different\0"));
        assert_eq!(row.changes.as_deref(), Some("Checkout changed · Refresh"));
    }
}
