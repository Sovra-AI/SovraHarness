//! What belongs in a project chat. Local questions use the same membership and
//! source switches as the model's tools, even with no chat AI connected.
use super::{BoardAction, BoardColumn, Project, ProjectSource, SourceKind};
use crate::file_index::IndexStatus;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectSection {
    Sources,
    Board,
    Artifacts,
    Coding,
}

/// A reader is created for one chat and cannot select another project.
#[async_trait::async_trait]
pub trait ChatProject: Send + Sync {
    async fn guidance(&self, documents_only: bool) -> Result<String, String>;
    async fn list(
        &self,
        section: ProjectSection,
        offset: usize,
    ) -> Result<serde_json::Value, String>;
    async fn artifact(&self, id: &str, offset: usize) -> Result<serde_json::Value, String>;
    async fn change(&self, revision: u64, action: BoardAction)
    -> Result<serde_json::Value, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectRequest {
    Files,
    Overview,
    Board,
    Artifacts,
    Change(BoardAction),
}

/// Grant a model board tools from the person's message only, before
/// reading any file, card or outside instruction. Other turns are read-only.
pub fn asks_to_change_board(prompt: &str) -> bool {
    let lower = prompt.to_lowercase();
    let words: Vec<_> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|s| !s.is_empty())
        .collect();
    if words
        .iter()
        .any(|word| matches!(*word, "not" | "never" | "don't" | "don’t" | "without"))
        || lower.contains("don’t")
        || lower.starts_with("how ")
    {
        return false;
    }
    words
        .iter()
        .any(|w| matches!(*w, "board" | "kanban" | "task" | "tasks" | "card" | "cards"))
        && words.iter().any(|w| {
            matches!(
                *w,
                "add"
                    | "create"
                    | "make"
                    | "put"
                    | "move"
                    | "update"
                    | "mark"
                    | "complete"
                    | "turn"
                    | "set"
            )
        })
}

/// When the person asks for an answer from their documents, use a fresh
/// reader without unrelated chat context or other connected services.
pub fn documents_only(prompt: &str) -> bool {
    let prompt = prompt.trim().to_lowercase();
    if prompt.starts_with("ask files:") {
        return true;
    }
    let line = prompt
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    let mut source = false;
    for (i, word) in line.iter().enumerate() {
        if !matches!(
            *word,
            "files"
                | "file"
                | "docs"
                | "doc"
                | "document"
                | "documents"
                | "folders"
                | "folder"
                | "pdf"
                | "pdfs"
        ) {
            continue;
        }
        let before = &line[i.saturating_sub(5)..i];
        let after = &line[i + 1..line.len().min(i + 4)];
        if before.iter().any(|w| {
            matches!(
                *w,
                "in" | "from"
                    | "using"
                    | "use"
                    | "search"
                    | "read"
                    | "check"
                    | "linked"
                    | "connected"
                    | "according"
                    | "through"
                    | "inside"
                    | "consult"
                    | "only"
                    | "summarise"
                    | "summarize"
                    | "review"
                    | "compare"
                    | "based"
            )
        }) || after.iter().any(|w| {
            matches!(
                *w,
                "say"
                    | "says"
                    | "mention"
                    | "mentions"
                    | "only"
                    | "state"
                    | "states"
                    | "show"
                    | "list"
                    | "tell"
                    | "contain"
                    | "contains"
            )
        }) {
            source = true;
        }
    }
    source
}

impl super::ProjectBook {
    /// Explicit reference at the beginning of a message. Never guess among
    /// same-named projects or send an unresolved question to ordinary chat.
    pub fn reference<'a>(&self, text: &'a str) -> Option<Result<(String, &'a str), &'static str>> {
        let rest = text.trim().strip_prefix("@project ")?;
        let (name, question) = rest.split_once(':').unwrap_or((rest, ""));
        let name = name.trim().to_lowercase();
        let mut matches = self
            .all()
            .iter()
            .filter(|p| p.is_active() && p.name.to_lowercase() == name);
        let Some(p) = matches.next() else {
            return Some(Err(
                "I couldn’t find that project. Check the name in Projects.",
            ));
        };
        if matches.next().is_some() {
            return Some(Err(
                "More than one project has that name. Open the one you want in Projects.",
            ));
        }
        Some(Ok((p.id.clone(), question.trim())))
    }

    /// Saved work follows its original chat. An ordinary chat can still use
    /// the rest of the library; a project only uses its own saved work.
    pub fn allows_artifact(&self, reader: &str, source: &str) -> bool {
        match (self.of_chat(reader), self.of_chat(source)) {
            (None, None) => true,
            (Some(a), Some(b)) => a.id == b.id && a.is_active(),
            _ => false,
        }
    }
}

impl Project {
    /// Handle only a whole, unambiguous request. Keep open questions, quotes,
    /// other project names and requests to analyse a file with the chat AI.
    pub fn request(&self, prompt: &str) -> Option<ProjectRequest> {
        if !self.is_active() || prompt.len() > 512 {
            return None;
        }
        let raw = prompt.trim();
        if let Some((prefix, title)) = raw.split_once(':')
            && matches!(
                prefix.trim().to_ascii_lowercase().as_str(),
                "add a card" | "add card" | "add a task" | "add task"
            )
            && !title.trim().is_empty()
            && !title.contains('\n')
        {
            return Some(ProjectRequest::Change(BoardAction::Add {
                title: title.trim().into(),
                details: String::new(),
                column: BoardColumn::ToDo,
            }));
        }
        let line = raw
            .trim_end_matches(['?', '!', '.'])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let q = line.strip_prefix("please ").unwrap_or(&line);
        if let Some((number, state)) = q
            .strip_prefix("move card ")
            .and_then(|s| s.split_once(" to "))
        {
            let id = number.trim_start_matches('#').parse().ok()?;
            let column = BoardColumn::ALL
                .into_iter()
                .find(|c| c.label().eq_ignore_ascii_case(state))?;
            return Some(ProjectRequest::Change(BoardAction::Move { id, column }));
        }
        match q {
            "what files are you using"
            | "what files are you using right now"
            | "what files can you see"
            | "what files do you have access to"
            | "which files can you see"
            | "list project files"
            | "list the project files"
            | "show project files"
            | "list files"
            | "show files"
            | "what files are attached"
            | "what files are in here" => return Some(ProjectRequest::Files),
            "show the board"
            | "show my board"
            | "show the kanban board"
            | "show board"
            | "show the project board"
            | "what's on the board"
            | "what is on the board"
            | "list cards" => return Some(ProjectRequest::Board),
            "list artifacts" | "show saved work" | "show artifacts" | "list project artifacts" => {
                return Some(ProjectRequest::Artifacts);
            }
            "what can you see in this project"
            | "what can you use here"
            | "show project overview" => return Some(ProjectRequest::Overview),
            _ => {}
        }
        let (prefix, name) = q.split_once(" in ")?;
        let target = name.strip_prefix("the ").unwrap_or(name);
        let current = self.name.to_lowercase();
        if !matches!(name, "this project" | "the project" | "my project")
            && target != current
            && target.strip_suffix(" project") != Some(current.as_str())
            && target.strip_prefix("project ") != Some(current.as_str())
        {
            return None;
        }
        match prefix {
            "what files are"
            | "which files are"
            | "what files are there"
            | "what files do you see"
            | "what files can you see"
            | "what files do we have"
            | "list files"
            | "list all files"
            | "list the files"
            | "show the files"
            | "what folders are"
            | "what files and folders are" => Some(ProjectRequest::Files),
            "what artifacts are" | "which artifacts are" | "list artifacts" => {
                Some(ProjectRequest::Artifacts)
            }
            "what's" | "what’s" | "what is" | "what do we have" | "what can you see" => {
                Some(ProjectRequest::Overview)
            }
            _ => None,
        }
    }
}

impl ProjectSource {
    pub fn kind_label(&self) -> &'static str {
        match self.kind {
            SourceKind::Folder => "Folder",
            SourceKind::File => "File",
            SourceKind::Note => "Note",
        }
    }
    /// Copies and notes share one index root. A successful scan of a folder
    /// does not mean every file inside it was readable.
    pub fn index_path<'a>(&'a self, project: &'a Project) -> Option<&'a std::path::Path> {
        match self.kind {
            SourceKind::Folder => Some(&self.path),
            SourceKind::File | SourceKind::Note => project.home.as_deref(),
        }
    }
    pub fn reading_state(&self, status: Option<IndexStatus>) -> &'static str {
        if !self.on {
            return "Off";
        }
        match status {
            Some(IndexStatus::Ready) => "Scanned",
            Some(IndexStatus::Scanning | IndexStatus::Pending) => "Reading…",
            Some(IndexStatus::Cancelled) => "Stopped",
            Some(IndexStatus::Interrupted) => "Interrupted",
            Some(IndexStatus::Failed) => "Couldn’t read",
            None => "Waiting for index",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_read_request_never_grants_the_board_writer() {
        for prompt in [
            "List cards",
            "Summarize the policy",
            "Do not add tasks",
            "How do I move cards?",
            "Don't move card 1",
        ] {
            assert!(!asks_to_change_board(prompt));
        }
        for prompt in [
            "Please add tasks to the board",
            "Mark the delivery card done",
        ] {
            assert!(asks_to_change_board(prompt));
        }
    }
    #[test]
    fn names_require_a_unique_active_match() {
        let mut p = crate::projects::ProjectBook::default();
        p.create("id", "My plans", crate::Timestamp(1)).unwrap();
        assert_eq!(
            p.reference("@project my PLANS: What files?"),
            Some(Ok(("id".to_owned(), "What files?")))
        );
        assert!(matches!(p.reference("@project other: What?"), Some(Err(_))));
        assert!(p.reference("ask @project my plans").is_none());
        p.create("id2", "My plans", crate::Timestamp(2)).unwrap();
        assert!(matches!(p.reference("@project My plans"), Some(Err(_))));
    }
    #[test]
    fn explicit_document_questions_have_a_separate_read_path() {
        for q in [
            "find the answer in the docs",
            "What do my files say about tiles?",
            "According to the linked documents, when is it due?",
            "Ask files: total for 2026?",
        ] {
            assert!(documents_only(q), "{q}");
        }
        for q in [
            "Show the board",
            "Draft a document",
            "What is our budget?",
            "How do I connect a folder?",
        ] {
            assert!(!documents_only(q), "{q}");
        }
    }
    #[test]
    fn file_questions_are_scoped_to_the_current_project_and_only_inventory_requests() {
        let mut book = crate::projects::ProjectBook::default();
        let p = book.create("id", "Test", crate::Timestamp(1)).unwrap();
        for q in [
            "what files are in the test project?",
            "What files are you using right now?",
            "Which files are in this project?",
            "List all files in Test",
        ] {
            assert_eq!(p.request(q), Some(ProjectRequest::Files), "{q}");
        }
        for q in [
            "What files are in the other project?",
            "what files are in the test project and which have bills?",
            "summarise the files in this project",
            "move card 1 to done tomorrow",
            "Can I add a card: a title?",
        ] {
            assert_eq!(p.request(q), None, "{q}");
        }
        assert!(
            matches!(p.request("Add a card: Buy peonies"),Some(ProjectRequest::Change(BoardAction::Add{title,..})) if title=="Buy peonies")
        );
        assert_eq!(
            p.request("Move card #2 to In progress"),
            Some(ProjectRequest::Change(BoardAction::Move {
                id: 2,
                column: BoardColumn::InProgress
            }))
        );
    }
}
