//! User-initiated navigation and reviews. Commands here can open a picker,
//! never accept its result, grant access, send a copy or run a program.
pub const PROJECT_HELP: &str = "\
**Capture an idea**\n\
• `Add note Budget: The limit is 500` · `Show notes` · `Show note Budget`\n\
• `Append to note Budget: Include delivery`\n\n\
**Run a meeting**\n\
• `Create meeting: Weekly` · `Add note to meeting Weekly: Action: Call Malik`\n\
• `Link note Budget to meeting Weekly` copies the note.\n\
• `Show meeting Weekly` · `Add actions from meeting Weekly` · `Open meetings`\n\
• `Record microphone` · `Record computer audio` · `Record screen` open recording options.\n\n\
**Manage work**\n\
• `Show project status` · `Add todo to call Malik tomorrow at 9am` · `Show board`\n\
• `Move card 1 to In progress` · `Set reminder for card 1 at 14:30` · `Mark card 1 done`\n\
• `Rename card 1 to Check quote` · `Archive card 1` · `Restore card 1`\n\n\
**Manage the project**\n\
• `Add files` · `Add folder` · `Show sources` · `Turn off source Plan.pdf` · `Refresh source Plan.pdf`\n\
• `Add chat` · `Show chats` · `Show artifacts` · `Open artifact Plan` · `Link coding project`\n\
• `Project instructions` · `Rename project` · `Share project` to choose a group and review a copy.\n\n\
In any chat, type @ and choose your project before the request.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectAction {
    Home,
    Board,
    Card(u64),
    Meetings,
    EditMeeting(String),
    Files,
    Folder,
    Sources,
    Add,
    Remove(String),
    Code,
    OpenCode(String),
    ChooseChat,
    Chats,
    OpenChat(String),
    NewChat,
    Artifact(String),
    Share(String),
    Rename,
    Instructions,
    Delete,
    StopRecording,
    Record(Option<crate::projects::RecordingSource>),
    Draft(&'static str),
}

pub fn project_action(input: &str) -> Option<ProjectAction> {
    use crate::projects::RecordingSource as R;
    use ProjectAction as A;
    let raw = input.trim();
    if raw.len() > 512 || raw.contains(['\n', '\r']) {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    let q = lower.strip_prefix("please ").unwrap_or(&lower);
    let action = match q.trim_end_matches(['.', '!', '?']) {
        "open project" | "open this project" | "manage project" => A::Home,
        "open board" | "open the board" | "open kanban" | "open project board" => A::Board,
        "open meetings" | "open meeting notes" | "manage meetings" => A::Meetings,
        "add new note" | "new note" | "add a note" | "add note" | "create note"
        | "create a note" | "create new note" | "add a new note" | "add note:"
        | "add new note:" => A::Draft("Add note: "),
        "new meeting" | "add meeting" | "create meeting" | "create meeting:"
        | "add new meeting" | "start meeting" | "start a meeting" => A::Draft("Create meeting: "),
        "new task" | "add card" | "add a task" | "new todo" | "add todo" | "add todo to"
        | "add task" | "add to-do" | "add a to-do" => A::Draft("Add todo to "),
        "add file" | "add files" | "attach file" | "attach files" | "add a file"
        | "attach a file" | "upload files" => A::Files,
        "attach folder" | "add folder" | "attach a folder" | "add a folder" | "link folder" => {
            A::Folder
        }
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
            let number = q
                .strip_prefix("edit card ")?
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
}
