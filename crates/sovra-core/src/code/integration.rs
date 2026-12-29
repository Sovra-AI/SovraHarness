//! Review a specific pair of commits before changing the checked-out project.
//! Instructions are for the person or their helper. Git never interprets them.
use serde::{Deserialize, Serialize};

pub const MAX_INSTRUCTIONS: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    List,
    Preview,
    Merge,
    Pull,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub project: String,
    pub request: String,
    pub action: Action,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub head: String,
    #[serde(default)]
    pub tip: String,
    #[serde(default)]
    pub upstream: String,
    #[serde(default)]
    pub instructions: String,
    #[serde(default)]
    pub confirmed: bool,
}

impl Request {
    pub fn read(project: &str, request: String, source: Option<&str>) -> Self {
        Self {
            project: project.into(),
            request,
            action: if source.is_some() {
                Action::Preview
            } else {
                Action::List
            },
            source: source.unwrap_or_default().into(),
            target: String::new(),
            head: String::new(),
            tip: String::new(),
            upstream: String::new(),
            instructions: String::new(),
            confirmed: false,
        }
    }

    pub fn valid(&self) -> bool {
        let name = |s: &str| {
            !s.is_empty()
                && s.len() <= 1024
                && !s.starts_with('-')
                && !s.chars().any(|c| c.is_control() || c.is_whitespace())
        };
        let oid = |s: &str| matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit());
        if self.project.is_empty()
            || self.project.len() > 4096
            || self.project.chars().any(char::is_control)
            || self.request.is_empty()
            || self.request.len() > 96
            || !self
                .request
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            || self.instructions.len() > MAX_INSTRUCTIONS
            || self.instructions.contains('\0')
        {
            return false;
        }
        match self.action {
            Action::List | Action::Preview => {
                !self.confirmed
                    && self.target.is_empty()
                    && self.tip.is_empty()
                    && self.head.is_empty()
                    && self.upstream.is_empty()
                    && self.instructions.is_empty()
                    && if self.action == Action::Preview {
                        name(&self.source)
                    } else {
                        self.source.is_empty()
                    }
            }
            Action::Merge => {
                self.confirmed
                    && name(&self.source)
                    && name(&self.target)
                    && self.source != self.target
                    && oid(&self.tip)
                    && oid(&self.head)
                    && self.upstream.is_empty()
            }
            Action::Pull => {
                self.confirmed
                    && name(&self.target)
                    && name(&self.upstream)
                    && oid(&self.head)
                    && self.source.is_empty()
                    && self.tip.is_empty()
                    && self.instructions.is_empty()
            }
        }
    }

    /// The current review belongs to one project and exactly the revisions shown.
    /// An older review, or one superseded by a different device, never authorizes a write.
    pub fn reviewed(&self, last: Option<&Report>) -> bool {
        if !self.valid() {
            return false;
        }
        if matches!(self.action, Action::List | Action::Preview) {
            return true;
        }
        last.is_some_and(|r| {
            r.phase == Phase::Ready
                && self.project == r.project
                && self.target == r.target
                && self.head == r.head
                && self.request != r.request
                // A merge preview also reports the destination's upstream.
                // Only a pull review leaves the source and its tip empty.
                && self.source == r.source
                && self.tip == r.tip
                && match self.action {
                    Action::Merge => r.commits > 0,
                    Action::Pull => self.upstream == r.upstream,
                    Action::List | Action::Preview => false,
                }
        })
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Checking,
    Ready,
    Merging,
    Updating,
    Done,
    Blocked,
}

#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Branch {
    pub name: String,
    pub tip: String,
    pub folder: String,
    pub subject: String,
}

#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub project: String,
    pub request: String,
    pub phase: Phase,
    pub message: String,
    pub steps: Vec<String>,
    pub target: String,
    pub head: String,
    pub upstream: String,
    pub branches: Vec<Branch>,
    pub source: String,
    pub tip: String,
    pub commits: u64,
    /// For local review only. Paired devices keep their existing report format.
    #[serde(skip)]
    pub commit_preview: Vec<super::git_map::Commit>,
    pub files: Vec<String>,
}

impl Report {
    pub fn start(req: &Request) -> Self {
        let (phase, message) = match req.action {
            Action::List => (Phase::Checking, "Checking the current branch…"),
            Action::Preview => (Phase::Checking, "Checking how the branches fit together…"),
            Action::Merge => (Phase::Merging, "Checking the reviewed commits again…"),
            Action::Pull => (
                Phase::Updating,
                "Checking the project before downloading updates…",
            ),
        };
        Self {
            project: req.project.clone(),
            request: req.request.clone(),
            source: req.source.clone(),
            target: req.target.clone(),
            head: req.head.clone(),
            upstream: req.upstream.clone(),
            tip: req.tip.clone(),
            message: message.to_owned(),
            phase,
            ..Self::default()
        }
    }

    pub fn step(&mut self, text: impl Into<String>) {
        self.steps
            .push(std::mem::replace(&mut self.message, text.into()));
    }

    pub fn finish(&mut self, phase: Phase, text: impl Into<String>) {
        self.step(text);
        self.phase = phase;
    }

    pub fn confirmed(&self, request: String, instructions: String) -> Request {
        let pull = self.source.is_empty();
        Request {
            project: self.project.clone(),
            request,
            action: if pull { Action::Pull } else { Action::Merge },
            source: self.source.clone(),
            target: self.target.clone(),
            head: self.head.clone(),
            tip: self.tip.clone(),
            upstream: if pull {
                self.upstream.clone()
            } else {
                String::new()
            },
            instructions,
            confirmed: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consent_is_for_one_pair_of_commits_and_one_project() {
        let preview = Request::read("/work", "review".into(), Some("feature/a"));
        assert!(preview.reviewed(None));
        let mut report = Report::start(&preview);
        report.target = "main".into();
        report.head = "1".repeat(40);
        report.tip = "2".repeat(40);
        report.commits = 2;
        let mut req = report.confirmed("apply".into(), "Check tests".into());
        assert!(!req.reviewed(Some(&report)));
        report.finish(Phase::Ready, "Ready");
        assert!(req.reviewed(Some(&report)));
        req.confirmed = false;
        assert!(!req.valid());
        req.confirmed = true;
        req.project = "/other".into();
        assert!(!req.reviewed(Some(&report)));
        req.project = "/work".into();
        req.tip = "3".repeat(40);
        assert!(!req.reviewed(Some(&report)));
        req.instructions = "x".repeat(MAX_INSTRUCTIONS + 1);
        assert!(!req.valid());
    }

    #[test]
    fn pull_is_pinned_to_the_shown_tracking_branch() {
        let mut report = Report::start(&Request::read("/work", "list".into(), None));
        report.target = "main".into();
        report.head = "a".repeat(64);
        report.upstream = "origin/main".into();
        report.finish(Phase::Ready, "Ready");
        let req = report.confirmed("pull".into(), String::new());
        assert!(req.reviewed(Some(&report)));
        report.upstream = "elsewhere/main".into();
        assert!(!req.reviewed(Some(&report)));
    }

    #[test]
    fn a_merge_preview_cannot_replace_the_review_for_a_pull_on_the_same_branch() {
        let mut list = Report::start(&Request::read("/work", "list".into(), None));
        list.target = "main".into();
        list.head = "a".repeat(40);
        list.upstream = "origin/main".into();
        list.finish(Phase::Ready, "Ready");
        let pull = list.confirmed("pull".into(), String::new());
        let mut preview = Report::start(&Request::read("/work", "review".into(), Some("feature")));
        preview.target.clone_from(&list.target);
        preview.head.clone_from(&list.head);
        preview.upstream.clone_from(&list.upstream);
        preview.tip = "b".repeat(40);
        preview.commits = 1;
        preview.finish(Phase::Ready, "Ready");
        let merge = preview.confirmed("merge".into(), String::new());

        assert!(pull.reviewed(Some(&list)));
        assert!(merge.reviewed(Some(&preview)));
        assert!(!merge.reviewed(Some(&list)));
        assert!(!pull.reviewed(Some(&preview)));
    }
}
