//! User-initiated navigation and reviews. Commands here can open a picker,
//! never accept its result, grant access, send a copy or run a program.
use super::notes::{after, after_any};
use crate::projects::SourceKind;
use std::path::{Component, PathBuf};

pub const PROJECT_HELP: &str = "\
Say it in your own words, for example:\n\n\
- Make a board for the party with three tasks: a band, invitations and balloons\n\
- Remind me about the band on Friday at 10\n\
- What do our files say about the budget?\n\n\
Or type one of these. They also work without an AI.\n\n\
**Boards and tasks**\n\n\
- See them: “Show boards”, “Open board Design”, “Show project status”\n\
- Add: “Create board: Design”, “Add task to Design: Pick tiles”\n\
- Change a task: “Move task 1 to In progress”, “Mark task 1 done”, “Rename task 1 to Check quote”, “Edit task 1”\n\
- Be reminded: “Add todo to call Malik tomorrow at 9am”, “Set reminder for task 1 at 14:30”, “List reminders”\n\
- Put away: “Archive task 1” or “Delete task 1”, “List archived tasks”, “Restore task 1”\n\
- Change a board: “Rename board Design to Layout”, “Move task 1 to board Design”, “Delete board Layout”\n\n\
**Notes and meetings**\n\n\
- Notes: “Add note Budget: The limit is 500”, “Append to note Budget: Include delivery”, “Show notes”, “Show note Budget”, “Open note Budget”\n\
- Meetings: “Create meeting: Weekly”, “Add note to meeting Weekly: Action: Call Malik”, “Show meeting Weekly”, “Open meetings”\n\
- Tasks from a meeting: “Add actions from meeting Weekly”\n\
- A note in a meeting: “Link note Budget to meeting Weekly”\n\
- Recordings: “Record microphone”, “Record computer audio”, “Record screen”\n\n\
**Files and the project**\n\n\
- Files: “Add files”, “Add folder”, “Show sources”, “Open file Plan.pdf”, “Turn off source Plan.pdf”, “Refresh source Plan.pdf”\n\
- Find: “Show chats”, “Show artifacts”, “Show recordings”, “Open artifact Plan”\n\
- The project: “Project instructions”, “Rename project”, “Share project”, “Add chat”, “Open agents”, “Link coding project”\n\n\
In any other chat, type @ and choose this project first.";

/// What is still missing after the beginning of a command that Sovra wrote in the box.
pub fn draft_hint(beginning: &str) -> &'static str {
    match beginning {
        "Create board: " => "Write the name of the new board, then send it.",
        "Create meeting: " => "Write the name of the meeting, then send it.",
        "Add note: " => "Write your note, then send it.",
        _ => "Write what there is to do, then send it.",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectAction {
    Home,
    Board,
    OpenBoard(String),
    Agents,
    Card(u64),
    Meetings,
    EditMeeting(String),
    Files,
    Folder,
    ReviewSource(Result<PathBuf, &'static str>),
    OpenSource(SourceKind, String),
    Sources,
    Add,
    Remove(String),
    Code,
    OpenCode(String),
    ChooseChat,
    Chats,
    OpenChat(String),
    NewChat,
    Saved,
    Recordings,
    Artifact(String),
    Share(String),
    Rename,
    Instructions,
    Delete,
    StopRecording,
    Record(Option<crate::projects::RecordingSource>),
    Draft(&'static str),
}

/// A pasted location never goes to the chat AI, even when it needs correction.
/// Leave the actual type and readability checks to the regular runtime importer.
fn source_action(raw: &str) -> Option<ProjectAction> {
    let raw = after(raw, "please").unwrap_or(raw);
    let rest = after_any(raw, &["add", "attach", "link", "upload"])?;
    let noun = after_any(rest, &["this", "the", "a", "my"]).unwrap_or(rest);
    // Strip punctuation only for a picker command. A pasted filename can
    // itself end in punctuation and must be reviewed exactly as written.
    let noun = if noun.contains(char::is_whitespace) || noun.contains(':') {
        noun
    } else {
        noun.trim_end_matches(['.', '!', '?'])
    };
    let (picker, path) = if let Some(path) = after_any(noun, &["file", "files"]) {
        (ProjectAction::Files, path)
    } else {
        (
            ProjectAction::Folder,
            after_any(noun, &["folder", "directory"])?,
        )
    };
    let had_colon = path.starts_with(':');
    let path = path.strip_prefix(':').unwrap_or(path).trim();
    if matches!(path, "" | "!" | "." | "?") {
        return Some(picker);
    }
    if !looks_like_path_or_url(path, had_colon) {
        return None;
    }
    Some(ProjectAction::ReviewSource(review_path(path)))
}

fn looks_like_path_or_url(text: &str, had_colon: bool) -> bool {
    if had_colon {
        return true;
    }
    let bytes = text.as_bytes();
    let drive_letter = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    text.starts_with(['/', '\\', '~', '.', '"', '\'', '`'])
        || drive_letter
        || text.contains("://")
        || text.contains('/')
        || text.contains('\\')
        || text.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn review_path(text: &str) -> Result<PathBuf, &'static str> {
    const FULL_PATH: &str =
        "Paste the full path to one file or folder on this computer, or use Add to choose it.";
    let text = match text.chars().next() {
        Some(quote @ ('"' | '\'' | '`')) => text[1..]
            .strip_suffix(quote)
            .filter(|s| !s.contains(quote))
            .ok_or(FULL_PATH)?,
        _ => text,
    };
    let path = PathBuf::from(text);
    if text.len() > 4096
        || text.starts_with("//")
        || text.starts_with(r"\\")
        || text.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        || !path.is_absolute()
        || path.parent().is_none()
        || path.components().any(|c| c == Component::ParentDir)
    {
        return Err(FULL_PATH);
    }
    Ok(path)
}

fn opens_board(text: &str) -> bool {
    let Some(rest) = after_any(text, &["open", "bring up", "show me", "pull up"]) else {
        return false;
    };
    let name = after_any(rest, &["the", "my", "this"]).unwrap_or(rest);
    matches!(
        name,
        "board" | "project board" | "kanban" | "kanban board" | "camban board" | "kanban view"
    )
}

pub fn project_action(input: &str) -> Option<ProjectAction> {
    use crate::projects::RecordingSource as R;
    use ProjectAction as A;
    let raw = input.trim();
    if let Some(action) = source_action(raw) {
        return Some(action);
    }
    let raw = super::operations::without_please(raw);
    if raw.len() > 512 || raw.contains(['\n', '\r']) {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    let q = lower.strip_prefix("please ").unwrap_or(&lower);
    let action = match q.trim_end_matches(['.', '!', '?']) {
        "open project" | "open this project" | "manage project" => A::Home,
        command if opens_board(command) => A::Board,
        "show my kanban board" | "show kanban board" | "show my camban board" => A::Board,
        "open agents" | "show agents" | "show my agents" | "add an agent" | "add agent"
        | "add agents" | "manage agents" | "open helpers" | "add a helper" | "show helpers" => {
            A::Agents
        }
        "open artifacts" | "open saved work" | "show artifacts" | "show saved work" => A::Saved,
        "open recordings"
        | "show recordings"
        | "show my recordings"
        | "open project recordings" => A::Recordings,
        "open meetings" | "open meeting notes" | "manage meetings" => A::Meetings,
        "add new note" | "new note" | "add a note" | "add note" | "create note"
        | "create a note" | "create new note" | "add a new note" | "add note:"
        | "add new note:" => A::Draft("Add note: "),
        "new meeting" | "add meeting" | "create meeting" | "create meeting:"
        | "add new meeting" | "start meeting" | "start a meeting" => A::Draft("Create meeting: "),
        "new board" | "create board" | "create a board" | "create a new board" | "add board"
        | "add a board" | "add a new board" | "make a board" | "create board:" => {
            A::Draft("Create board: ")
        }
        "new task" | "add card" | "add a task" | "new todo" | "add todo" | "add todo to"
        | "add task" | "add to-do" | "add a to-do" => A::Draft("Add todo to "),
        "manage sources" | "open sources" | "manage files" => A::Sources,
        "add to project" | "add to this project" => A::Add,
        "add coding project"
        | "link coding project"
        | "link a coding project"
        | "manage coding projects"
        | "unlink coding project" => A::Code,
        "add chat" | "attach chat" | "add existing chat" | "link chat" => A::ChooseChat,
        "show chats" | "list chats" | "show project chats" | "remove chat" | "manage chats" => {
            A::Chats
        }
        "new project chat" | "start a new project chat" => A::NewChat,
        "share"
        | "share project"
        | "share this project"
        | "share with a group"
        | "share project with a group"
        | "stop sharing"
        | "manage sharing" => A::Share(String::new()),
        "rename project" | "rename this project" => A::Rename,
        "edit instructions" | "project instructions" | "edit project instructions" => {
            A::Instructions
        }
        "delete project" | "delete this project" => A::Delete,
        "stop recording" | "save recording" => A::StopRecording,
        "record" | "start recording" | "record meeting" | "record a meeting"
        | "recording options" => A::Record(None),
        "record mic" | "record microphone" | "record my mic" | "record my microphone" => {
            A::Record(Some(R::Microphone))
        }
        "record computer audio" | "record system audio" | "record pc audio" => {
            A::Record(Some(R::System))
        }
        "record screen" | "record my screen" | "record the screen" => A::Record(Some(R::Screen)),
        _ => {
            for (prefix, kind) in [
                ("open note ", SourceKind::Note),
                ("open file ", SourceKind::File),
                ("open folder ", SourceKind::Folder),
            ] {
                if let Some(rest) = q.strip_prefix(prefix) {
                    let name = raw[raw.len() - rest.len()..].trim();
                    return Some(A::OpenSource(kind, name.into()));
                }
            }
            if let Some(rest) = q.strip_prefix("open ")
                && let Some(name) = super::operations::the_board(&raw[raw.len() - rest.len()..])
                && let Some(name) = super::operations::only_a_name(name)
            {
                return Some(A::OpenBoard(name.into()));
            }
            for (prefix, constructor) in [
                ("open meeting ", A::EditMeeting as fn(String) -> A),
                ("edit meeting ", A::EditMeeting),
                ("open chat ", A::OpenChat),
                ("open artifact ", A::Artifact),
                ("open coding project ", A::OpenCode),
                ("remove source ", A::Remove),
                ("remove file ", A::Remove),
                ("remove folder ", A::Remove),
                ("remove note ", A::Remove),
                ("share project with ", A::Share),
                ("share this project with ", A::Share),
                ("share with ", A::Share),
            ] {
                if let Some(rest) = q.strip_prefix(prefix) {
                    return Some(constructor(raw[raw.len() - rest.len()..].trim().into()));
                }
            }
            let number = ["edit card ", "edit task ", "open task "]
                .iter()
                .find_map(|prefix| q.strip_prefix(prefix))?
                .trim()
                .trim_start_matches('#')
                .parse()
                .ok()?;
            A::Card(number)
        }
    };
    Some(action)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// What the help says to type is understood, and it is easy to read.
    #[test]
    fn everything_the_help_offers_to_type_is_understood() {
        let mut book = crate::projects::ProjectBook::default();
        let project = book.create("k", "Kitchen", crate::Timestamp(1)).unwrap();
        let examples: Vec<_> = PROJECT_HELP
            .split('“')
            .skip(1)
            .filter_map(|rest| rest.split_once('”'))
            .map(|(example, _)| example)
            .collect();
        assert!(examples.len() > 40, "{}", examples.len());
        for example in examples {
            assert!(
                project.request(example).is_some() || project_action(example).is_some(),
                "{example}"
            );
        }
        assert!(!PROJECT_HELP.contains('`') && !PROJECT_HELP.contains('•'));
    }

    #[test]
    fn only_explicit_requests_open_reviews_and_names_keep_their_spelling() {
        assert_eq!(
            project_action("Please share project with Design"),
            Some(ProjectAction::Share("Design".into()))
        );
        assert_eq!(
            project_action("add new note"),
            Some(ProjectAction::Draft("Add note: "))
        );
        for typed in [
            "Open board Design",
            "open the Design board",
            "Open my “Design” board.",
        ] {
            assert_eq!(
                project_action(typed),
                Some(ProjectAction::OpenBoard("Design".into())),
                "{typed}"
            );
        }
        for typed in ["Open the board", "Open my board", "Open the project board"] {
            assert!(
                !matches!(project_action(typed), Some(ProjectAction::OpenBoard(_))),
                "{typed}"
            );
        }
        assert_eq!(
            project_action("Open board Design please"),
            Some(ProjectAction::OpenBoard("Design".into()))
        );
        assert_eq!(
            project_action("edit card #12"),
            Some(ProjectAction::Card(12))
        );
        for q in [
            "Can we share project with Design?",
            "Add note: open board",
            "Do not record screen",
            "open meeting A\nopen board",
        ] {
            assert_eq!(project_action(q), None);
        }
    }

    #[test]
    fn opens_only_the_requested_source_kind_and_preserves_the_name() {
        for (request, kind, name) in [
            ("Open note Budget", SourceKind::Note, "Budget"),
            ("Open folder Design Docs", SourceKind::Folder, "Design Docs"),
            ("Please open file Plan.pdf", SourceKind::File, "Plan.pdf"),
        ] {
            assert_eq!(
                project_action(request),
                Some(ProjectAction::OpenSource(kind, name.into()))
            );
        }
        assert_eq!(project_action("Show note Budget"), None);
        assert_eq!(project_action("Add note: open file Plan.pdf"), None);
    }

    #[test]
    fn a_source_path_is_for_review_only_and_keeps_spelling_and_spaces() {
        let path = if cfg!(windows) {
            r"C:\Users\Ann\Design docs"
        } else {
            "/home/Ann/Design docs"
        };
        for query in [
            format!("add this folder {path}"),
            format!("Please attach a file: \"{path}\""),
            format!("link the folder '{path}'"),
            format!("add file `{path}`"),
        ] {
            assert_eq!(
                project_action(&query),
                Some(ProjectAction::ReviewSource(Ok(path.into()))),
                "{query}"
            );
        }
        assert_eq!(
            project_action("add this folder"),
            Some(ProjectAction::Folder)
        );
        assert_eq!(project_action("attach a file"), Some(ProjectAction::Files));
        assert_eq!(project_action("Add note: add folder /tmp/private"), None);
        assert_eq!(project_action("Don't add this folder /tmp/private"), None);
        assert_eq!(project_action("add filetype checks to the code"), None);
        for prose in [
            "Add a file called config.rs with default settings",
            "Add files for the unit tests",
            "Add a folder for components",
            "Upload a file to S3",
        ] {
            assert_eq!(project_action(prose), None, "{prose}");
        }
    }

    #[test]
    fn unsafe_or_incomplete_paths_stay_local_for_correction() {
        for query in [
            "Add folder /",
            "Add folder //server/share",
            r"Attach file \\server\share",
            "Add folder /tmp/../other",
            "Add this folder ./reports",
            "Add file \"/path",
            "Attach file /tmp/check\nAdd file /etc/hosts",
            "Add folder /tmp/\u{202E}hidden",
            "Add file https://example.com",
        ] {
            assert!(
                matches!(
                    project_action(query),
                    Some(ProjectAction::ReviewSource(Err(_)))
                ),
                "{query}"
            );
        }
    }

    #[test]
    fn open_project_tools_from_chat_without_hijacking_questions_or_note_contents() {
        for query in [
            "Bring up my camban board",
            "Please bring up the Kanban board.",
            "open my board",
            "show me the project board",
            "Open kanban",
        ] {
            assert_eq!(project_action(query), Some(ProjectAction::Board), "{query}");
        }
        assert_eq!(
            project_action("Open saved work"),
            Some(ProjectAction::Saved)
        );
        assert_eq!(
            project_action("show recordings"),
            Some(ProjectAction::Recordings)
        );
        assert_eq!(project_action("show artifacts"), Some(ProjectAction::Saved));
        for query in ["Open agents", "add an agent", "show agents", "add agents"] {
            assert_eq!(
                project_action(query),
                Some(ProjectAction::Agents),
                "{query}"
            );
        }
        for query in [
            "Show board",
            "Add note: Open my board",
            "Do not add agents",
            "Open board and remove tasks",
        ] {
            assert_eq!(project_action(query), None, "{query}");
        }
    }
}
