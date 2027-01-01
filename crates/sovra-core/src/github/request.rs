//! Everything an agent may ask of GitHub, one variant per tool, and the checks that
//! keep model-written names, paths and searches safe to put into a GitHub address.
//!
//! Every request says how much it changes ([`GitHubRequest::impact`]). A change
//! that matters (a merge, a file, closing) happens only after the person's own
//! click: the Allow card for a helper's tool, or the named button in Code for a
//! pull request Sovra opened. Nothing is ever deleted, so a prompt hidden in an
//! issue cannot change code or remove anything.

/// A repository written `owner/name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoName {
    pub owner: String,
    pub name: String,
}

impl RepoName {
    /// Reads `owner/name`, or a `github.com/owner/name/…` link.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let text = text
            .strip_prefix("https://")
            .or_else(|| text.strip_prefix("http://"))
            .unwrap_or(text);
        let text = text.strip_prefix("www.").unwrap_or(text);
        let text = text.strip_prefix("github.com/").unwrap_or(text);
        let mut parts = text.trim_matches('/').split('/');
        let owner = parts.next().unwrap_or_default();
        let name = parts
            .next()
            .unwrap_or_default()
            .trim_end_matches(".git")
            .to_owned();
        let owner_ok = (1..=39).contains(&owner.len())
            && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let name_ok = (1..=100).contains(&name.len())
            && name != "."
            && name != ".."
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if owner_ok && name_ok {
            Ok(Self {
                owner: owner.to_owned(),
                name,
            })
        } else {
            Err("`repo` must look like owner/name, for example octocat/hello-world.".into())
        }
    }

    pub fn full(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

/// A file or folder path inside a repository, with every segment checked.
/// Empty means the top folder.
pub fn clean_repo_path(path: &str) -> Result<String, String> {
    let path = path.trim().trim_matches('/');
    if path.is_empty() {
        return Ok(String::new());
    }
    if path.len() > 1_000 || path.contains('\\') || path.chars().any(char::is_control) {
        return Err("That path can't be read.".into());
    }
    let segments: Vec<&str> = path.split('/').collect();
    if segments
        .iter()
        .any(|segment| segment.is_empty() || *segment == "." || *segment == "..")
    {
        return Err("A path can't contain empty parts, `.` or `..`.".into());
    }
    Ok(segments.join("/"))
}

/// A branch, tag or commit name. `None` when blank (the default branch).
pub fn clean_reference(reference: Option<&str>) -> Result<Option<String>, String> {
    let Some(reference) = reference.map(str::trim).filter(|r| !r.is_empty()) else {
        return Ok(None);
    };
    let ok = reference.len() <= 200
        && !reference.contains("..")
        && !reference.starts_with('/')
        && reference
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'));
    if ok {
        Ok(Some(reference.to_owned()))
    } else {
        Err("`ref` must be a branch, tag or commit name.".into())
    }
}

/// Which kind of item a search looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchKind {
    Issues,
    PullRequests,
}

/// GitHub's issue search needs to be told issues or pull requests; adds that unless
/// the query already says.
pub fn search_query(query: &str, kind: SearchKind) -> String {
    let query = query.trim();
    let says = query.split_whitespace().any(|word| {
        let word = word.to_ascii_lowercase();
        word == "is:issue"
            || word == "is:pr"
            || word == "is:pull-request"
            || word.starts_with("type:")
    });
    if says {
        return query.to_owned();
    }
    let qualifier = match kind {
        SearchKind::Issues => "is:issue",
        SearchKind::PullRequests => "is:pr",
    };
    if query.is_empty() {
        qualifier.to_owned()
    } else {
        format!("{query} {qualifier}")
    }
}

/// How a pull request's commits land on the target branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MergeMethod {
    /// Every commit, plus a merge commit (GitHub's default).
    #[default]
    Merge,
    /// One commit with all the changes.
    Squash,
    /// Every commit, replayed on top of the target branch.
    Rebase,
}

impl MergeMethod {
    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "squash" => Self::Squash,
            "rebase" => Self::Rebase,
            _ => Self::Merge,
        }
    }

    pub const fn api_name(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Squash => "squash",
            Self::Rebase => "rebase",
        }
    }
}

/// What a pull-request review says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReviewVerdict {
    /// Notes only; neither approves nor blocks.
    #[default]
    Comment,
    Approve,
    RequestChanges,
}

impl ReviewVerdict {
    pub fn parse(text: &str) -> Self {
        match text
            .trim()
            .to_ascii_lowercase()
            .replace([' ', '-'], "_")
            .as_str()
        {
            "approve" | "approved" => Self::Approve,
            "request_changes" | "changes_requested" | "changes" => Self::RequestChanges,
            _ => Self::Comment,
        }
    }

    pub const fn api_name(self) -> &'static str {
        match self {
            Self::Comment => "COMMENT",
            Self::Approve => "APPROVE",
            Self::RequestChanges => "REQUEST_CHANGES",
        }
    }
}

/// How much a request changes on GitHub, which decides who must agree first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GitHubImpact {
    /// Only looks.
    Reads,
    /// Adds something small and visible, signed as the person: an issue, a
    /// comment, new labels, a branch, a pull request to look at. Done when the
    /// person asked for it in the conversation.
    Adds,
    /// Changes code or what others rely on: merging, changing a file, closing or
    /// reopening, approving or blocking a pull request. Sovra shows an Allow
    /// button first and only goes ahead when the person presses it.
    NeedsYourOk,
}

/// A label name as GitHub accepts it: one line, not empty, at most 50 characters.
pub fn clean_label(label: &str) -> Result<String, String> {
    let label = label.trim();
    if label.is_empty() || label.chars().count() > 50 || label.chars().any(char::is_control) {
        Err("A label must be one short line of text.".into())
    } else {
        Ok(label.to_owned())
    }
}

/// A GitHub username, with or without `@`.
pub fn clean_login(login: &str) -> Result<String, String> {
    let login = login.trim().trim_start_matches('@');
    let ok = (1..=39).contains(&login.len())
        && !login.starts_with('-')
        && login.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if ok {
        Ok(login.to_owned())
    } else {
        Err(format!("`{login}` is not a GitHub username."))
    }
}

/// A new branch name: a branch-like ref that is not blank.
pub fn clean_branch(branch: &str) -> Result<String, String> {
    match clean_reference(Some(branch)) {
        Ok(Some(branch))
            if !branch.ends_with('/')
                && !std::path::Path::new(&branch)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("lock")) =>
        {
            Ok(branch)
        }
        Ok(_) | Err(_) => Err("`branch` must be a branch name, like fix-typo.".into()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitHubRequest {
    /// The person's repositories, most recently changed first; `query` filters by name.
    ListRepositories {
        query: Option<String>,
        limit: u32,
    },
    /// GitHub search words, e.g. `repo:octocat/hello-world is:open author:@me`.
    Search {
        query: String,
        kind: SearchKind,
        limit: u32,
    },
    /// Code search across the repositories the person can see.
    SearchCode {
        query: String,
        limit: u32,
    },
    /// What GitHub is telling the person about: reviews asked of them, mentions,
    /// replies, failed checks. Unread only, unless `include_read`.
    Notifications {
        include_read: bool,
        limit: u32,
    },
    /// A repository's description, default branch, size of its to-do list.
    RepoOverview {
        repo: RepoName,
    },
    ListBranches {
        repo: RepoName,
        limit: u32,
    },
    /// Recent commits on `reference` (default branch when `None`), optionally
    /// only those touching `path`.
    ListCommits {
        repo: RepoName,
        reference: Option<String>,
        path: String,
        limit: u32,
    },
    ListReleases {
        repo: RepoName,
        limit: u32,
    },
    /// Recent automatic check runs (GitHub Actions), optionally on one branch.
    ListWorkflowRuns {
        repo: RepoName,
        branch: Option<String>,
        limit: u32,
    },
    /// An issue or pull request with its latest comments.
    ReadIssue {
        repo: RepoName,
        number: u64,
    },
    /// A repository's pull requests, newest first: the open ones proposing
    /// `branch` when one is named, otherwise every open one. Code asks before it
    /// opens a pull request, so a branch never gets a second.
    ListPullRequests {
        repo: RepoName,
        branch: Option<String>,
        limit: u32,
    },
    /// A pull request's changed files and whether its checks passed.
    ReadPullRequest {
        repo: RepoName,
        number: u64,
    },
    /// A file's text, or a folder's list, at `reference` (default branch when `None`).
    ReadFile {
        repo: RepoName,
        path: String,
        reference: Option<String>,
    },
    CreateIssue {
        repo: RepoName,
        title: String,
        body: String,
    },
    Comment {
        repo: RepoName,
        number: u64,
        body: String,
    },
    /// Adds and removes labels on an issue or pull request.
    Label {
        repo: RepoName,
        number: u64,
        add: Vec<String>,
        remove: Vec<String>,
    },
    /// Asks people to take on an issue or pull request.
    Assign {
        repo: RepoName,
        number: u64,
        people: Vec<String>,
    },
    /// A new branch from `from` (the default branch when `None`).
    CreateBranch {
        repo: RepoName,
        branch: String,
        from: Option<String>,
    },
    /// Proposes merging `from_branch` into `into_branch` (the default branch when `None`).
    CreatePullRequest {
        repo: RepoName,
        title: String,
        body: String,
        from_branch: String,
        into_branch: Option<String>,
        draft: bool,
    },
    /// Marks every notification up to now as read.
    MarkNotificationsRead,
    /// Closes (`open: false`) or reopens an issue or pull request.
    SetOpen {
        repo: RepoName,
        number: u64,
        open: bool,
    },
    Review {
        repo: RepoName,
        number: u64,
        verdict: ReviewVerdict,
        body: String,
    },
    Merge {
        repo: RepoName,
        number: u64,
        method: MergeMethod,
        /// The commit the pull request must still end at. With one, GitHub
        /// refuses when a newer commit was pushed since it was read, so nothing
        /// is merged that nobody looked at. `None` merges whatever is there.
        head: Option<String>,
    },
    /// Creates or replaces one text file with a commit on `branch` (the default
    /// branch when `None`).
    WriteFile {
        repo: RepoName,
        path: String,
        branch: Option<String>,
        content: String,
        message: String,
    },
}

impl GitHubRequest {
    /// Whether it changes anything on GitHub.
    pub fn changes_things(&self) -> bool {
        self.impact() != GitHubImpact::Reads
    }

    /// Who must agree before it happens. See [`GitHubImpact`].
    pub fn impact(&self) -> GitHubImpact {
        match self {
            Self::ListRepositories { .. }
            | Self::Search { .. }
            | Self::SearchCode { .. }
            | Self::Notifications { .. }
            | Self::RepoOverview { .. }
            | Self::ListBranches { .. }
            | Self::ListCommits { .. }
            | Self::ListReleases { .. }
            | Self::ListWorkflowRuns { .. }
            | Self::ReadIssue { .. }
            | Self::ListPullRequests { .. }
            | Self::ReadPullRequest { .. }
            | Self::ReadFile { .. } => GitHubImpact::Reads,
            Self::CreateIssue { .. }
            | Self::Comment { .. }
            | Self::Assign { .. }
            | Self::CreateBranch { .. }
            | Self::CreatePullRequest { .. } => GitHubImpact::Adds,
            Self::Label { remove, .. } => {
                if remove.is_empty() {
                    GitHubImpact::Adds
                } else {
                    GitHubImpact::NeedsYourOk
                }
            }
            Self::MarkNotificationsRead => GitHubImpact::NeedsYourOk,
            Self::Review { verdict, .. } => match verdict {
                ReviewVerdict::Comment => GitHubImpact::Adds,
                ReviewVerdict::Approve | ReviewVerdict::RequestChanges => GitHubImpact::NeedsYourOk,
            },
            Self::SetOpen { .. } | Self::Merge { .. } | Self::WriteFile { .. } => {
                GitHubImpact::NeedsYourOk
            }
        }
    }
}
