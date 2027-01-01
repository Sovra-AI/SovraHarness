//! The Allow card for GitHub changes that matter.
//!
//! Issues, comments and code are written by other people, so a model reading them
//! can be talked into things. Merging, changing a file, closing and approving
//! therefore never happen on the model's word: the runtime shows this card and
//! waits for the person's own click. The card is built only from the checked
//! request, so what the person agrees to is exactly what will be sent.

use super::clip_text;
use super::request::{GitHubImpact, GitHubRequest, MergeMethod, ReviewVerdict};

/// How long the card waits for an answer before nothing happens.
pub const APPROVAL_WAIT_SECS: u64 = 10 * 60;

const NOTE_CHARS: usize = 400;

/// One change waiting for the person's Allow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubApproval {
    pub id: u64,
    /// `owner/name`.
    pub repo: String,
    /// One plain sentence, e.g. "Merge pull request #12".
    pub action: String,
    /// What the person should know before agreeing, one fact per line.
    pub details: Vec<String>,
    /// Complete proposed file text, shown in a scrollable review area before Allow.
    pub review_content: Option<String>,
    /// Where to look on GitHub first.
    pub url: String,
}

/// The card for `request`, or `None` when it does not need the person's Allow.
pub fn approval_for(id: u64, request: &GitHubRequest) -> Option<GitHubApproval> {
    if request.impact() != GitHubImpact::NeedsYourOk {
        return None;
    }
    let (repo, action, details, url, review_content) = match request {
        GitHubRequest::Merge {
            repo,
            number,
            method,
            head: _,
        } => (
            repo.full(),
            format!("Merge pull request #{number}"),
            vec![
                "Its changes become part of the branch it asks to join.".to_owned(),
                match method {
                    MergeMethod::Merge => "Every commit is kept, plus a merge commit.",
                    MergeMethod::Squash => "All its commits are combined into one.",
                    MergeMethod::Rebase => "Its commits are replayed on top, one by one.",
                }
                .to_owned(),
            ],
            format!("https://github.com/{}/pull/{number}", repo.full()),
            None,
        ),
        GitHubRequest::WriteFile {
            repo,
            path,
            branch,
            content,
            message,
        } => {
            let details = vec![
                format!("File: {path}"),
                match branch {
                    Some(branch) => format!("Branch: {branch}"),
                    None => "Branch: the repository's main branch".to_owned(),
                },
                format!("Note saved with it: {}", one_line(message, NOTE_CHARS)),
                format!(
                    "Review the complete new text below: {} lines, {} characters.",
                    content.lines().count(),
                    content.chars().count()
                ),
            ];
            let url = match branch {
                Some(branch) => format!("https://github.com/{}/blob/{branch}/{path}", repo.full()),
                None => format!("https://github.com/{}", repo.full()),
            };
            (
                repo.full(),
                format!("Change the file {path}"),
                details,
                url,
                Some(content.clone()),
            )
        }
        GitHubRequest::SetOpen { repo, number, open } => (
            repo.full(),
            if *open {
                format!("Reopen #{number}")
            } else {
                format!("Close #{number}")
            },
            vec![if *open {
                "It shows as open again. Nothing else changes.".to_owned()
            } else {
                "It shows as closed. It can be reopened later; nothing is deleted.".to_owned()
            }],
            format!("https://github.com/{}/issues/{number}", repo.full()),
            None,
        ),
        GitHubRequest::Label {
            repo,
            number,
            add,
            remove,
        } => {
            let mut details = Vec::new();
            if !add.is_empty() {
                details.push(format!("Add labels: {}", add.join(", ")));
            }
            if !remove.is_empty() {
                details.push(format!("Remove labels: {}", remove.join(", ")));
            }
            (
                repo.full(),
                format!("Update labels on #{number}"),
                details,
                format!("https://github.com/{}/issues/{number}", repo.full()),
                None,
            )
        }
        GitHubRequest::MarkNotificationsRead => (
            // This changes the state of every notification received so far.
            "GitHub".to_owned(),
            "Mark all current notifications as read".to_owned(),
            vec!["This includes notifications you have not opened yet.".into()],
            "https://github.com/notifications".to_owned(),
            None,
        ),
        GitHubRequest::Review {
            repo,
            number,
            verdict,
            body,
        } => {
            let mut details = vec![match verdict {
                ReviewVerdict::Approve => "Your approval can let it be merged.".to_owned(),
                ReviewVerdict::RequestChanges => {
                    "It stays blocked until the changes are made.".to_owned()
                }
                ReviewVerdict::Comment => String::new(),
            }];
            if !body.trim().is_empty() {
                details.push(format!("Your note: {}", one_line(body, NOTE_CHARS)));
            }
            details.retain(|line| !line.is_empty());
            (
                repo.full(),
                match verdict {
                    ReviewVerdict::Approve => format!("Approve pull request #{number}"),
                    ReviewVerdict::RequestChanges => {
                        format!("Ask for changes on pull request #{number}")
                    }
                    ReviewVerdict::Comment => format!("Review pull request #{number}"),
                },
                details,
                format!("https://github.com/{}/pull/{number}", repo.full()),
                None,
            )
        }
        GitHubRequest::ListRepositories { .. }
        | GitHubRequest::Search { .. }
        | GitHubRequest::SearchCode { .. }
        | GitHubRequest::Notifications { .. }
        | GitHubRequest::RepoOverview { .. }
        | GitHubRequest::ListBranches { .. }
        | GitHubRequest::ListCommits { .. }
        | GitHubRequest::ListReleases { .. }
        | GitHubRequest::ListWorkflowRuns { .. }
        | GitHubRequest::ReadIssue { .. }
        | GitHubRequest::ListPullRequests { .. }
        | GitHubRequest::ReadPullRequest { .. }
        | GitHubRequest::ReadFile { .. }
        | GitHubRequest::CreateIssue { .. }
        | GitHubRequest::Comment { .. }
        | GitHubRequest::Assign { .. }
        | GitHubRequest::CreateBranch { .. }
        | GitHubRequest::CreatePullRequest { .. } => return None,
    };
    Some(GitHubApproval {
        id,
        repo,
        action,
        details,
        review_content,
        url,
    })
}

/// Why nothing happened, told to the model so it can say so plainly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalOutcome {
    Allowed,
    Refused,
    /// Nobody answered within [`APPROVAL_WAIT_SECS`].
    NoAnswer,
    /// GitHub was disconnected while the card waited.
    Disconnected,
}

impl ApprovalOutcome {
    /// What the model is told when the change did not happen.
    pub fn refusal(self) -> Option<&'static str> {
        match self {
            Self::Allowed => None,
            Self::Refused => Some(
                "The person pressed Don't allow, so nothing changed on GitHub. Don't try \
                 again unless they ask.",
            ),
            Self::NoAnswer => Some(
                "Nobody pressed Allow on Sovra's screen within 10 minutes, so nothing \
                 changed on GitHub. Ask the person to try again when they are at the computer.",
            ),
            Self::Disconnected => {
                Some("GitHub was disconnected before the person answered, so nothing changed.")
            }
        }
    }
}

/// The card says the text came from the model, so the person reads it as a
/// proposal rather than as Sovra's own words.
pub const APPROVAL_NOTE: &str = "Sovra asks before it changes anything that matters on GitHub. \
Check it is what you asked for. Text from issues or files can try to trick an assistant, so if \
you didn't ask for this, press Don't allow.";

fn one_line(text: &str, limit: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    clip_text(&flat, limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::RepoName;

    fn repo() -> RepoName {
        RepoName::parse("octocat/hello").expect("repo")
    }

    #[test]
    fn only_changes_that_matter_ask_first() {
        let reads = GitHubRequest::ReadIssue {
            repo: repo(),
            number: 1,
        };
        let comment = GitHubRequest::Comment {
            repo: repo(),
            number: 1,
            body: "hi".into(),
        };
        let note_review = GitHubRequest::Review {
            repo: repo(),
            number: 1,
            verdict: ReviewVerdict::Comment,
            body: "looks fine".into(),
        };
        assert_eq!(approval_for(1, &reads), None);
        assert_eq!(approval_for(1, &comment), None);
        assert_eq!(approval_for(1, &note_review), None);
        for request in [
            GitHubRequest::Merge {
                repo: repo(),
                number: 7,
                method: MergeMethod::Squash,
                head: None,
            },
            GitHubRequest::SetOpen {
                repo: repo(),
                number: 7,
                open: false,
            },
            GitHubRequest::Review {
                repo: repo(),
                number: 7,
                verdict: ReviewVerdict::Approve,
                body: String::new(),
            },
            GitHubRequest::WriteFile {
                repo: repo(),
                path: "README.md".into(),
                branch: None,
                content: "# Hello".into(),
                message: "Say hello".into(),
            },
        ] {
            let card = approval_for(9, &request).expect("asks first");
            assert_eq!(card.id, 9);
            assert_eq!(card.repo, "octocat/hello");
            assert!(card.url.starts_with("https://github.com/octocat/hello"));
            assert_ne!(card.action, "");
            assert_ne!(card.details, Vec::<String>::new());
        }
    }

    #[test]
    fn the_card_contains_the_complete_file_before_allow() {
        let content = (1..=20)
            .map(|n| format!("line {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let card = approval_for(
            3,
            &GitHubRequest::WriteFile {
                repo: repo(),
                path: "docs/guide.md".into(),
                branch: Some("fix-typo".into()),
                content: content.clone(),
                message: "Fix   the\ntypo".into(),
            },
        )
        .expect("asks first");
        assert_eq!(card.action, "Change the file docs/guide.md");
        assert!(card.details.contains(&"Branch: fix-typo".to_owned()));
        assert!(
            card.details
                .contains(&"Note saved with it: Fix the typo".to_owned())
        );
        assert!(card.details.iter().any(|line| line.contains("20 lines")));
        assert_eq!(card.review_content.as_deref(), Some(content.as_str()));
        assert!(card.review_content.as_deref().unwrap().ends_with("line 20"));
        assert_eq!(
            card.url,
            "https://github.com/octocat/hello/blob/fix-typo/docs/guide.md"
        );
    }

    #[test]
    fn label_removals_and_bulk_mark_read_show_explicit_allow_cards() {
        let label_removal = GitHubRequest::Label {
            repo: repo(),
            number: 12,
            add: vec!["needs-review".into()],
            remove: vec!["approved".into()],
        };
        assert_eq!(label_removal.impact(), GitHubImpact::NeedsYourOk);
        let card = approval_for(4, &label_removal).expect("removing a label asks first");
        assert_eq!(card.action, "Update labels on #12");
        assert!(
            card.details
                .iter()
                .any(|line| line == "Add labels: needs-review")
        );
        assert!(
            card.details
                .iter()
                .any(|line| line == "Remove labels: approved")
        );

        let mark_read = GitHubRequest::MarkNotificationsRead;
        assert_eq!(mark_read.impact(), GitHubImpact::NeedsYourOk);
        let card = approval_for(5, &mark_read).expect("bulk mark-read asks first");
        assert_eq!(card.action, "Mark all current notifications as read");
        assert!(
            card.details
                .iter()
                .any(|line| line.contains("not opened yet"))
        );
    }

    #[test]
    fn adding_labels_alone_does_not_require_the_stronger_allow_card() {
        let request = GitHubRequest::Label {
            repo: repo(),
            number: 12,
            add: vec!["needs-review".into()],
            remove: Vec::new(),
        };
        assert_eq!(request.impact(), GitHubImpact::Adds);
        assert!(approval_for(6, &request).is_none());
    }

    #[test]
    fn closing_says_it_can_be_undone_and_merge_says_how() {
        let close = approval_for(
            1,
            &GitHubRequest::SetOpen {
                repo: repo(),
                number: 4,
                open: false,
            },
        )
        .expect("asks");
        assert_eq!(close.action, "Close #4");
        assert!(close.details[0].contains("nothing is deleted"));
        let merge = approval_for(
            2,
            &GitHubRequest::Merge {
                repo: repo(),
                number: 4,
                method: MergeMethod::Squash,
                head: None,
            },
        )
        .expect("asks");
        assert_eq!(merge.action, "Merge pull request #4");
        assert!(
            merge
                .details
                .iter()
                .any(|line| line.contains("combined into one"))
        );
    }

    #[test]
    fn every_outcome_but_allowed_tells_the_model_nothing_changed() {
        assert_eq!(ApprovalOutcome::Allowed.refusal(), None);
        for outcome in [
            ApprovalOutcome::Refused,
            ApprovalOutcome::NoAnswer,
            ApprovalOutcome::Disconnected,
        ] {
            assert!(
                outcome
                    .refusal()
                    .is_some_and(|text| text.contains("nothing changed"))
            );
        }
    }
}
