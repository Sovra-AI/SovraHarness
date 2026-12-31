//! What belongs in a project chat. Local questions use the same membership and
//! source switches as the model's tools, even with no chat AI connected.
mod controls;
mod notes;
mod operations;
pub use controls::{PROJECT_HELP, ProjectAction, project_action};
pub use notes::{NoteRequest, note_request};
pub use operations::{OperationRequest, ProjectEdit, operation_request};

use super::{BoardAction, BoardColumn, Project, ProjectSource, SourceKind};
use crate::file_index::IndexStatus;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectSection {
    Sources,
    Board,
    Artifacts,
    Meetings,
    Coding,
}

/// What the AI is told about the project a chat is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectGuidance {
    /// The project's name, what the person wrote about it and how to use the rest.
    /// Reads the same on every message until the person changes the project.
    pub standing: String,
    /// The project's files, board and saved work as they are now, as JSON.
    pub now: String,
}

/// A reader is created for one chat and cannot select another project.
#[async_trait::async_trait]
pub trait ChatProject: Send + Sync {
    async fn guidance(&self, documents_only: bool) -> Result<ProjectGuidance, String>;
    async fn list(
        &self,
        section: ProjectSection,
        offset: usize,
    ) -> Result<serde_json::Value, String>;
    async fn artifact(&self, id: &str, offset: usize) -> Result<serde_json::Value, String>;
    async fn change(
        &self,
        revision: u64,
        board_id: Option<&str>,
        action: BoardAction,
    ) -> Result<serde_json::Value, String>;
    /// What its boards and open tasks are called, for [`lets_change_board`].
    fn names(&self) -> Vec<String> {
        Vec::new()
    }
    /// Another change that puts something in order and takes nothing away.
    async fn arrange(&self, _: ProjectEdit) -> Result<serde_json::Value, String> {
        Err("That can’t be done from this chat.".into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectRequest {
    Files,
    Overview,
    Board,
    Artifacts,
    Meetings,
    Help,
    Note(NoteRequest),
    Operation(OperationRequest),
    Todo(String),
    Change(BoardAction),
}

/// Pasted notes and meeting transcripts can contain task commands. Their contents are
/// data, never permission to give the model a board writer. Nor is a "don't".
fn asks_for_no_change(prompt: &str) -> bool {
    let lower = prompt.to_lowercase();
    note_request(prompt).is_some()
        || prompt.split_whitespace().next().is_some_and(|word| {
            ["/note", "/project-note", "/new-meeting", "/project-meeting"]
                .iter()
                .any(|command| word.eq_ignore_ascii_case(command))
        })
        || words(&lower).any(|word| matches!(word, "not" | "never" | "don't" | "without"))
        || lower.contains("don’t")
        || lower.starts_with("how ")
}

fn words(lower: &str) -> impl Iterator<Item = &str> {
    lower
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|word| !word.is_empty())
}

/// Grant a model board tools from the person's message only, before
/// reading any file, card or outside instruction. Other turns are read-only.
pub fn asks_to_change_board(prompt: &str) -> bool {
    let lower = prompt.to_lowercase();
    !asks_for_no_change(prompt)
        && (lower.contains("to-do")
            || words(&lower).any(|w| {
                matches!(
                    w,
                    "board"
                        | "boards"
                        | "kanban"
                        | "task"
                        | "tasks"
                        | "card"
                        | "cards"
                        | "todo"
                        | "todos"
                )
            }))
        && words(&lower).any(|w| {
            matches!(
                w,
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
                    | "remind"
                    | "start"
                    | "finish"
                    | "tick"
            )
        })
}

/// The same for a message in a project whose boards and tasks have these `names`.
/// People say "remind me about the band", not "about the task". They also say yes to
/// what the helper offered to do. It is still the person's message that decides.
pub fn lets_change_board(prompt: &str, names: &[String]) -> bool {
    if asks_to_change_board(prompt) {
        return true;
    }
    if asks_for_no_change(prompt) {
        return false;
    }
    let lower = prompt.to_lowercase();
    let said: Vec<_> = words(&lower).collect();
    let agrees = said.len() <= 6
        && (matches!(
            said.first(),
            Some(&("yes" | "yeah" | "yep" | "ok" | "okay" | "sure"))
        ) || matches!(
            said.as_slice(),
            ["go", "ahead", ..] | ["do", "it" | "that", ..] | ["please", "do", ..]
        ));
    let question = matches!(
        said.first(),
        Some(
            &("what"
                | "which"
                | "when"
                | "who"
                | "where"
                | "why"
                | "is"
                | "are"
                | "did"
                | "does"
                | "has"
                | "have"
                | "was"
                | "were")
        )
    );
    let wants = said.iter().any(|w| {
        matches!(
            *w,
            "add"
                | "put"
                | "move"
                | "mark"
                | "remind"
                | "start"
                | "started"
                | "finish"
                | "finished"
                | "complete"
                | "completed"
                | "done"
                | "tick"
        )
    });
    // "I've hired the waiters" says that it is done.
    let reports = matches!(
        said.as_slice(),
        ["i've" | "we've", ..] | ["i" | "we", "have" | "just", ..]
    ) || ["i’ve ", "we’ve "]
        .iter()
        .any(|start| lower.starts_with(start));
    agrees
        || (wants || reports)
            && !question
            && names.iter().any(|name| {
                let name = name.to_lowercase();
                words(&name).any(|word| said.iter().any(|w| same_word(word, w)))
            })
}

/// "Book" and "booking", "invitation" and "invitations". Words that stand in any
/// sentence name nothing.
fn same_word(a: &str, b: &str) -> bool {
    let says_little = |word: &str| {
        matches!(
            word,
            "main"
                | "from"
                | "with"
                | "this"
                | "that"
                | "these"
                | "those"
                | "about"
                | "into"
                | "your"
                | "have"
                | "what"
                | "when"
                | "then"
                | "them"
                | "they"
                | "will"
                | "more"
                | "some"
                | "until"
                | "after"
                | "before"
        )
    };
    if says_little(a) || says_little(b) {
        return false;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    short.chars().count() >= 4 && long.starts_with(short) && long.len() - short.len() <= 3
}

/// Whether the person asks for something to be done again and again, or by itself: "every
/// Monday, count the files in my folder". No reading of documents can answer that.
///
/// Looked for only where such words say when: at the start, at the end, and in "make a
/// workflow". A question about "the rent each month" stays a question.
pub(crate) fn asks_for_a_routine(prompt: &str, words: &[&str]) -> bool {
    const ASKS: [&str; 9] = [
        "what", "which", "who", "how", "why", "where", "does", "is", "are",
    ];
    const TIMES: [&str; 21] = [
        "minute",
        "minutes",
        "hour",
        "hours",
        "day",
        "days",
        "morning",
        "afternoon",
        "evening",
        "night",
        "week",
        "weeks",
        "weekday",
        "month",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    const MAKES: [&str; 8] = [
        "make", "create", "build", "set", "plan", "want", "need", "start",
    ];
    /// "every second Monday" and "every 5 minutes" have a word between.
    const NEAR: usize = 3;
    /// "every Monday at nine in the morning" may end a sentence.
    const AT_THE_END: usize = 10;
    let says_when = |at: usize| {
        matches!(words[at], "every" | "each")
            && words[at + 1..]
                .iter()
                .take(NEAR)
                .any(|word| TIMES.contains(word))
    };
    let Some(first) = words.first() else {
        return false;
    };
    // "Can you tell me every Monday how many there are?" is a request all the same.
    let requests = matches!(
        *first,
        "can" | "could" | "will" | "would" | "please" | "every" | "each"
    );
    let asks = prompt.contains('?') && words.iter().any(|word| ASKS.contains(word));
    if ASKS.contains(first) || (asks && !requests) {
        return false;
    }
    let begins = says_when(0)
        || matches!(*first, "whenever" | "automate")
        || (*first == "when"
            && matches!(words.get(1), Some(&("a" | "an" | "any" | "new" | "there"))));
    let ends = (words.len().saturating_sub(AT_THE_END)..words.len()).any(says_when);
    let makes = words.iter().enumerate().any(|(at, word)| {
        matches!(*word, "workflow" | "workflows")
            && words[at.saturating_sub(4)..at]
                .iter()
                .any(|word| MAKES.contains(word))
    });
    begins || ends || makes
}

/// "Add a task to order the tea before the date in the file" is no question about the
/// file. Only what the message begins with counts, and it has to name a task or board
/// soon: "make a summary from the file for the board meeting" stays with the documents.
fn begins_with_a_change(lower: &str) -> bool {
    let mut said = words(lower)
        .skip_while(|w| matches!(*w, "please" | "can" | "could" | "would" | "you" | "now"));
    let near = match said.next() {
        Some("add" | "create" | "make" | "set") => 5,
        Some("put" | "move" | "mark" | "turn" | "remind") => usize::MAX,
        _ => return false,
    };
    asks_to_change_board(lower)
        && said.take(near).any(|w| {
            matches!(
                w,
                "board" | "boards" | "task" | "tasks" | "card" | "cards" | "todo" | "todos"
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
    if asks_for_a_routine(&prompt, &line) || begins_with_a_change(&prompt) {
        return false;
    }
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
        let raw = text.trim().strip_prefix('@')?;
        let explicit = raw.strip_prefix("project ").filter(|rest| {
            !project_command(rest)
                || !self
                    .all()
                    .iter()
                    .any(|p| p.is_active() && p.name.eq_ignore_ascii_case("project"))
        });
        let input = explicit.unwrap_or(raw);
        // Consume the longest name at a boundary, including spaces or colons
        // within the project title. The question itself keeps its spelling.
        let mut boundaries = input
            .char_indices()
            .take(super::MAX_PROJECT_NAME + 1)
            .filter_map(|(at, ch)| {
                (ch == ':' || (explicit.is_none() && ch.is_whitespace())).then_some(at)
            })
            .chain((input.len() <= super::MAX_PROJECT_NAME * 4).then_some(input.len()));
        let found = boundaries
            .by_ref()
            .filter(|&at| {
                let candidate = input[..at].trim_end().to_lowercase();
                self.all()
                    .iter()
                    .any(|p| p.is_active() && p.name.to_lowercase() == candidate)
            })
            .last();
        let Some(at) = found else {
            if explicit.is_some()
                || raw
                    .split_once(char::is_whitespace)
                    .is_some_and(|(_, q)| project_command(q.trim()))
            {
                return Some(Err(
                    "I couldn’t find that project. Type @ and choose a project.",
                ));
            }
            return None;
        };
        let (name, question) = (&input[..at], input[at..].trim_start_matches(':'));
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

    /// Original-chat permissions for running websites. Reading a linked
    /// item's text uses [`Self::may_read_artifact`] and never grants execution.
    pub fn allows_artifact(&self, reader: &str, source: &str) -> bool {
        match (self.of_chat(reader), self.of_chat(source)) {
            (None, None) => true,
            (Some(a), Some(b)) => a.id == b.id && a.is_active(),
            _ => false,
        }
    }
}

fn project_command(text: &str) -> bool {
    asks_to_change_board(text)
        || todo_title(text).is_some()
        || note_request(text).is_some()
        || operation_request(text).is_some()
        || project_action(text).is_some()
        || text.eq_ignore_ascii_case("project help")
        || text.starts_with('/')
}

/// "Buy lamps, put it on the Design board and set it to in progress" is more than what a
/// task is called. The helper understands it.
fn says_more(lower: &str) -> bool {
    words(lower).any(|word| matches!(word, "board" | "boards" | "column"))
        || lower.contains("in progress")
        || ["for each ", "for every ", "for all "]
            .iter()
            .any(|start| lower.starts_with(start))
        || ["put", "set", "move", "mark", "remind", "add"]
            .iter()
            .any(|next| {
                [", ", " and ", " then "]
                    .iter()
                    .any(|link| lower.contains(&format!("{link}{next} ")))
            })
}

fn todo_title(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    let rest = lower.strip_prefix("please ").unwrap_or(&lower);
    for verb in ["add ", "create ", "make ", "new ", ""] {
        let Some(tail) = rest.strip_prefix(verb) else {
            continue;
        };
        let noun = tail.strip_prefix("a ").unwrap_or(tail);
        for marker in ["to-do", "todo", "to do", "task"] {
            let Some(after) = noun.strip_prefix(marker) else {
                continue;
            };
            if !after.starts_with(':')
                && (verb.is_empty() || !after.starts_with(char::is_whitespace))
            {
                continue;
            }
            // After a colon stands the task, whatever it says.
            let exact = after.starts_with(':');
            let after = after.trim_start_matches(':').trim_start();
            let after = after.strip_prefix("to ").unwrap_or(after).trim_start();
            if !after.is_empty() && !after.contains('\n') && (exact || !says_more(after)) {
                return Some(&text[text.len() - after.len()..]);
            }
        }
    }
    None
}

impl Project {
    /// Handle only a whole, unambiguous request. Keep open questions, quotes,
    /// other project names and requests to analyse a file with the chat AI.
    pub fn request(&self, prompt: &str) -> Option<ProjectRequest> {
        if !self.is_active() {
            return None;
        }
        let raw = prompt.trim();
        if let Some(note) = note_request(raw) {
            return Some(ProjectRequest::Note(note));
        }
        if let Some(operation) = operation_request(raw) {
            return Some(ProjectRequest::Operation(operation));
        }
        if raw.len() > 512 {
            return None;
        }
        let raw = operations::without_please(raw);
        if let Some((prefix, title)) = raw.split_once(':')
            && matches!(
                prefix.trim().to_ascii_lowercase().as_str(),
                "add a card" | "add card"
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
        if let Some(title) = todo_title(raw) {
            return Some(ProjectRequest::Todo(title.into()));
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
            "help"
            | "what can you do here"
            | "project skills"
            | "project help"
            | "help with this project"
            | "project commands"
            | "what can i do in this project"
            | "what can you do in this project" => return Some(ProjectRequest::Help),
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
            "show meetings" | "list meetings" | "show meeting notes" | "list project meetings" => {
                return Some(ProjectRequest::Meetings);
            }
            "show todos"
            | "show to-dos"
            | "list todos"
            | "list to-dos"
            | "show tasks"
            | "list tasks"
            | "show the board"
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
            None => "Waiting to be read",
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
            "Add note: move all the tasks to Done",
            "Add notes: make a board",
            "Create meeting: move cards",
            "/note create a task",
            "Append to note Tasks: Make a new card",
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
    fn a_task_is_not_named_after_the_rest_of_the_sentence() {
        for (typed, title) in [
            ("Add a task to buy 20 lamps", Some("buy 20 lamps")),
            (
                "Add todo to call Malik and Sam tomorrow at 9am",
                Some("call Malik and Sam tomorrow at 9am"),
            ),
            (
                "Add a task: Paint the board, and set the table",
                Some("Paint the board, and set the table"),
            ),
            (
                "Add a task to buy 20 lamps, put it on the party board and set it to in progress",
                None,
            ),
            ("Add a task to buy lamps and remind me tomorrow", None),
            ("Add a task for every line in the meeting notes", None),
            ("Add a task to the Design board", None),
        ] {
            assert_eq!(todo_title(typed), title, "{typed}");
            assert!(title.is_some() || asks_to_change_board(typed), "{typed}");
        }
    }

    #[test]
    fn naming_a_task_or_agreeing_lets_the_helper_change_a_board() {
        let names = [
            "Main board",
            "Opening party",
            "book a band",
            "print invitations from Alex",
        ]
        .map(str::to_owned);
        for prompt in [
            "Remind me about booking the band on Friday at 10am.",
            "I finished the invitation",
            "I've booked the band",
            "We’ve printed the invitations",
            "I just booked the band!",
            "Could you move the band to Design?",
            "Yes please",
            "ok, do it",
            "Go ahead",
        ] {
            assert!(lets_change_board(prompt, &names), "{prompt}");
        }
        for prompt in [
            "What does the band cost?",
            "Is the band done?",
            "I've read the policy",
            "Remind me what the quote said",
            "Don't move the band",
            "No",
            "Yesterday the baker called and we talked about the oven",
            "Put the main point in an email from me",
            "Add note: move the band to Done",
        ] {
            assert!(!lets_change_board(prompt, &names), "{prompt}");
        }
        assert!(!lets_change_board("Remind me about booking the band", &[]));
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
    fn a_project_reference_keeps_source_commands_local_even_when_the_name_is_unknown() {
        let mut book = crate::projects::ProjectBook::default();
        book.create("a", "Kitchen refit", crate::Timestamp(1))
            .unwrap();
        assert_eq!(
            book.reference("@project Kitchen refit: Add this folder /home/Ann/Design docs"),
            Some(Ok(("a".into(), "Add this folder /home/Ann/Design docs")))
        );
        assert!(matches!(
            book.reference("@missing Add this folder /home/Ann/Design docs"),
            Some(Err(_))
        ));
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
            "What do the files say about the tasks we started?",
            "Make a summary from the file for the board meeting",
            "Which task in the file should I add first?",
        ] {
            assert!(documents_only(q), "{q}");
        }
        for q in [
            "Add a task to order the tea before the date in the file",
            "Please make three tasks from the plan in the file",
            "Can you put what the file says we need on the party board?",
        ] {
            assert!(!documents_only(q) && asks_to_change_board(q), "{q}");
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

    /// Regression: "in my Invoices folder" made this a question about the project's
    /// documents, so no workflow could be planned and no answer was found.
    #[test]
    fn what_is_to_be_done_again_and_again_is_no_question_about_documents() {
        for q in [
            "Every Monday at nine, count the files in my Invoices folder and show me the number.",
            "Check the files in my Invoices folder every weekday at 8.",
            "Read the notes file every second Friday at nine in the morning, please",
            "Each morning, summarise the new documents.",
            "Whenever a file lands in my Inbox folder, move it.",
            "When a new file appears in the Inbox folder, read it to me",
            "Can you check my Invoices folder every 30 minutes?",
            "Can you tell me how many files are in my Invoices folder every Monday?",
            "Make me a workflow that copies files from one folder into another",
            "Automate the files in my Invoices folder",
        ] {
            assert!(!documents_only(q), "{q}");
        }
        // Words about time in a question about what stands there change nothing.
        for q in [
            "What rent do the files say we pay every month?",
            "According to the lease file, the rent is due each month on which day, and to whom?",
            "Search the files for the workflow we agreed on",
            "When was the lease in this folder signed?",
            "Ask files: what happens every Monday?",
        ] {
            assert!(documents_only(q), "{q}");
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

#[cfg(test)]
mod mentions {
    use super::*;
    #[test]
    fn project_prefix_keeps_the_requested_todo_and_chooses_a_unique_longest_name() {
        let mut book = crate::projects::ProjectBook::default();
        let p = book.create("one", "test", crate::Timestamp(1)).unwrap();
        book.create("two", "Test room", crate::Timestamp(2))
            .unwrap();
        let (id, question) = book
            .reference("@test add todo to follow up with malik on ontractinng")
            .unwrap()
            .unwrap();
        assert_eq!(id, "one");
        assert_eq!(
            p.request(question),
            Some(ProjectRequest::Todo(
                "follow up with malik on ontractinng".into()
            ))
        );
        assert_eq!(
            book.reference("@TEST room Show meetings"),
            Some(Ok(("two".into(), "Show meetings")))
        );
        for command in [
            "add new note",
            "add note: Remember this",
            "add card: Call",
            "move card 2 to done",
            "record screen",
            "/note Budget: 500",
        ] {
            let request = format!("@missing {command}");
            assert!(
                matches!(book.reference(&request), Some(Err(_))),
                "{request}"
            );
        }
        assert_eq!(p.request("help"), Some(ProjectRequest::Help));
        assert_eq!(book.reference("@testing hello"), None);
        assert_eq!(book.reference("contact@test"), None);
        assert!(
            book.reference("@missing add todo to call")
                .unwrap()
                .is_err()
        );
        book.create("duplicate", "Test", crate::Timestamp(3))
            .unwrap();
        assert!(book.reference("@test add todo to call").unwrap().is_err());
    }
}
