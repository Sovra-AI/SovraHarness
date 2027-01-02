//! What the Code page says about itself to a screen reader and to a paired phone.
//!
//! A phone never sees a picture of the window: it rebuilds each screen from the
//! labelled elements Sovra reports (`docs/remote-control.md`, "Code on a phone").
//! The names and layouts here are that contract, so they are decided in one place
//! and pinned by tests; the phone apps read exactly these.

use super::{CallState, CodeCall, DiffLineKind, FileChange, TodoItem, TodoStatus};

/// The Code page as a whole; everything else here sits inside it.
pub const WORKSPACE: &str = "Code workspace";
/// The conversation with the helper in the open project.
pub const CONVERSATION: &str = "Code conversation";
/// The page that puts the session that needs the person in front. A phone reads
/// a session by opening it, as from the Sessions page; these name what it passes.
pub const COCKPIT: &str = "Cockpit";
/// The row of the project's sessions on that page.
pub const COCKPIT_SESSIONS: &str = "Sessions of this project";
/// The answers on the card of the session in front.
pub const COCKPIT_ANSWERS: &str = "Answers";
/// What the message box of the session in front is called, before its name.
pub const COCKPIT_MESSAGE_PREFIX: &str = "Message for ";
/// The box that starts a session while none is in front.
pub const COCKPIT_START: &str = "Say what you want done to start a session";
/// The helper's plan for the task.
pub const PLAN: &str = "Plan";
/// The list of projects.
pub const PROJECTS: &str = "Projects";
/// The project's files.
pub const FILES: &str = "Files";
/// The open file, or what the helper changed in it.
pub const VIEWER: &str = "File viewer";
/// The choices of how much the helper may do without asking.
pub const MODES: &str = "How much the helper may do";
/// The settings of the open project.
pub const MORE: &str = "More for this project";
/// Where a board project runs.
pub const CONNECT: &str = "Where this project runs";
/// The goal the helper is working toward.
pub const GOAL: &str = "Goal";
/// The Start page: where a project is chosen or made. It scrolls in a small window.
pub const START: &str = "Start a project";
/// What ends the name of the button that says how much the helper asks; the current
/// choice comes before it.
pub const MODE_CHIP_SUFFIX: &str = ". Choose how much the helper asks before it acts";
/// The project's settings, each named with its current choice after a colon.
pub const SETTING_MODEL: &str = "Code session model";
pub const SETTING_LANGUAGE: &str = "Language for new code";
pub const SETTING_THINKING: &str = "How much the helper thinks";
/// Said for a project that uses whatever model chat uses.
pub const CHAT_MODEL: &str = "Use the chat model";
/// Said when chat has no model in use yet.
pub const NO_CHAT_MODEL: &str = "No chat model yet";
/// The list of chat models a phone can switch to.
pub const CHAT_MODELS: &str = "Chat models";
/// What ends the name of the button that says the chat model in use.
pub const CHANGE_CHAT_SUFFIX: &str = ". Change the chat model";
/// Closes a model list without choosing one.
pub const CANCEL_MODEL_CHANGE: &str = "Cancel change";
/// Said when the computer has no other model to switch to.
pub const NO_OTHER_MODELS: &str = "No other models are listed yet.";
/// The list of models a Code project can use.
pub const CODE_MODELS: &str = "Code session models";
/// Opens that list.
pub const CHANGE_CODE_MODEL: &str = "Change the Code model";
/// Shows the next page of model names.
pub const SHOW_MORE_MODELS: &str = "Show more models";
/// How many model names one open list shows before [`SHOW_MORE_MODELS`].
pub const MODEL_PAGE: usize = 30;
/// Said for a project with no preferred language.
pub const ANY_LANGUAGE: &str = "Let the helper decide";
/// Joins the parts of a step or plan item: what it is, then the state it is in.
pub const SEPARATOR: &str = " · ";
/// The first line of a change, before the file's path.
pub const CHANGE_PREFIX: &str = "Changes to ";
/// The last line of a change that has more lines than are kept.
pub const CHANGE_CUT: &str = "More lines changed than are shown here.";

/// The state of one thing the helper did, in plain words.
pub fn step_state(state: CallState) -> &'static str {
    match state {
        CallState::Asking => "Waiting for you",
        CallState::Running => "Running",
        CallState::Background => "Running in background",
        CallState::Done => "Done",
        CallState::Declined => "Declined",
        CallState::Refused => "Blocked",
        CallState::Failed => "Didn't work",
    }
}

/// `Edit src/lib.rs · Done`: the step, then its state after the last separator. A very
/// long command is cut, so the state is never what a reader's limit takes off; what a
/// waiting step asks in full is [`request_text`].
pub fn step_label(call: &CodeCall) -> String {
    const ROOM: usize = crate::development::MAX_LABEL_CHARS - 64;
    let name = super::visible::visible(&call.summary);
    let mut name = name.as_ref();
    let mut cut = "";
    if let Some((end, _)) = name.char_indices().nth(ROOM) {
        name = &name[..end];
        cut = "…";
    }
    format!("{name}{cut}{SEPARATOR}{}", step_state(call.state))
}

/// Everything a waiting step asks to do, as one reading label carries it (a `Note`,
/// not the name of a control, which is cut much sooner). Says so when it is longer
/// than a screen reader or a phone is given at once.
pub fn request_text(call: &CodeCall) -> String {
    // Bytes, so never more than the characters a reading label keeps, with room for
    // the words that say it was cut.
    call.asks()
        .shown(crate::development::MAX_READING_CHARS - 320)
}

/// The state of one plan item, in plain words.
pub fn plan_state(status: TodoStatus) -> &'static str {
    match status {
        TodoStatus::Pending => "To do",
        TodoStatus::InProgress => "Doing now",
        TodoStatus::Completed => "Done",
        TodoStatus::Cancelled => "Dropped",
    }
}

/// `Write the tests · Doing now`, shaped like a step.
pub fn plan_label(item: &TodoItem) -> String {
    format!("{}{SEPARATOR}{}", item.content, plan_state(item.status))
}

/// The mark that starts each line of a change.
pub fn change_mark(kind: DiffLineKind) -> char {
    match kind {
        DiffLineKind::Added => '+',
        DiffLineKind::Removed => '−',
        DiffLineKind::Context => ' ',
        DiffLineKind::Gap => '⋯',
    }
}

/// A change as text: `Changes to <path>`, then one line per row, each starting with
/// its mark and a space. Lines the card leaves out end it with [`CHANGE_CUT`].
pub fn change_text(change: &FileChange) -> String {
    let mut text = format!("{CHANGE_PREFIX}{}", super::visible::visible(&change.path));
    for line in &change.lines {
        text.push('\n');
        text.push(change_mark(line.kind));
        text.push(' ');
        text.push_str(&line.text);
    }
    if change.truncated {
        text.push('\n');
        text.push_str(CHANGE_CUT);
    }
    text
}

/// An open file as text: its path on the first line, then what is in it. Only as much
/// as one reading label carries is taken, so a large file costs nothing per frame; the
/// observation marks the label as cut when there was more.
pub fn file_text(path: &str, text: &str) -> String {
    let shown = match text
        .char_indices()
        .nth(crate::development::MAX_READING_CHARS)
    {
        Some((end, _)) => &text[..end],
        None => text,
    };
    format!("{path}\n{shown}")
}

/// A drawing shown as a picture: there is nothing to read, so it says what it is.
pub fn drawing_label(name: &str) -> String {
    format!("{name}, a drawing")
}

/// `Framework: Which one do you want?` The options are named `Framework: <option>`.
pub fn question_label(header: &str, question: &str) -> String {
    if header.trim().is_empty() {
        question.to_owned()
    } else {
        format!("{header}: {question}")
    }
}

/// The name of one answer to a question.
pub fn option_label(header: &str, option: &str) -> String {
    if header.trim().is_empty() {
        option.to_owned()
    } else {
        format!("{header}: {option}")
    }
}

/// `How much the helper thinks: Think a little`: a setting and what it is set to. A
/// picker shows its choice only as text inside it, which is never reported.
pub fn setting_label(name: &str, value: &str) -> String {
    format!("{name}: {value}")
}

/// `Ask first. Choose how much the helper asks before it acts`: the button under the
/// message box that names the current choice and opens the list of them.
pub fn mode_chip_label(mode: &str) -> String {
    format!("{mode}{MODE_CHIP_SUFFIX}")
}

/// `Ask first: Every edit and every changing command asks you first.` One choice in
/// that list: its name, then what it means.
pub fn mode_choice_label(mode: &str, meaning: &str) -> String {
    format!("{mode}: {meaning}")
}

/// `Garden writer. Change the chat model`: the button under the chat box that names
/// the model in use and opens the list of the others.
pub fn chat_model_chip_label(name: &str) -> String {
    format!("{name}{CHANGE_CHAT_SUFFIX}")
}

/// A model name a person would recognize. When two models share a name, the
/// connection is added so each choice stays its own.
pub fn model_choice_name(name: &str, connection: &str, shared: bool) -> String {
    let name = name.trim();
    let connection = connection.trim();
    let base = if !name.is_empty() {
        name
    } else if !connection.is_empty() {
        connection
    } else {
        "Unnamed model"
    };
    if shared && !connection.is_empty() && base != connection {
        format!("{base}{SEPARATOR}{connection}")
    } else {
        base.to_owned()
    }
}

/// Names for `(model name, connection name)` rows, distinct when two share a name.
pub fn distinct_choice_names(rows: &[(&str, &str)]) -> Vec<String> {
    let bases: Vec<String> = rows
        .iter()
        .map(|(name, connection)| model_choice_name(name, connection, false))
        .collect();
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for base in &bases {
        *counts.entry(base.as_str()).or_default() += 1;
    }
    rows.iter()
        .zip(&bases)
        .map(|((name, connection), base)| {
            let shared = counts.get(base.as_str()).copied().unwrap_or(0) > 1;
            model_choice_name(name, connection, shared)
        })
        .collect()
}

/// Indexes of the model names one open list shows. `shown` is how many to offer;
/// fewer than [`MODEL_PAGE`] still offers a page of that size. The model in use is
/// included even when it sorts past that page.
pub fn model_page(len: usize, shown: usize, current: Option<usize>) -> Vec<usize> {
    let cap = shown.max(MODEL_PAGE);
    let mut page: Vec<usize> = (0..len.min(cap)).collect();
    if let Some(current) = current.filter(|index| *index < len)
        && !page.contains(&current)
    {
        page.push(current);
    }
    page
}

/// Whether names remain after [`model_page`].
pub fn model_page_has_more(len: usize, page: &[usize]) -> bool {
    page.len() < len
}

/// The request waiting on the Start page, said in full (the page shows a short form).
pub fn waiting_request(request: &str, sends: bool) -> String {
    if sends {
        format!("The helper starts on this as soon as you choose: “{request}”")
    } else {
        format!("Open a project to continue: “{request}”")
    }
}

/// The board a project carried from chat is for, said on the Start page:
/// `For your Raspberry Pi 5 at pi@kitchen.local. You can change this under More.`
pub fn waiting_board(name: &str, address: &str) -> String {
    let address = address.trim();
    if address.is_empty() {
        format!("For your {name}. You can change this under More.")
    } else {
        format!("For your {name} at {address}. You can change this under More.")
    }
}

/// What the Start page says when chat only asked to begin: the helper waits to be
/// told what to make.
pub const WAITING_TO_BEGIN: &str = "Once it is saved, tell the helper what you want to make.";

/// Said where words of a chat are missing that can be a group's: the folder can be for
/// other people.
pub const NOT_PASSED_ON: &str =
    "Some of the chat was not passed on, because it can hold what a group shared.";

/// The same on the Start page, where the person can still say it in their own words.
pub fn left_in_the_chat() -> String {
    format!("{NOT_PASSED_ON} Tell the helper yourself what it needs from there.")
}

/// The Start page's title. A request from chat asks where to save its project first.
pub fn start_title(asking: bool) -> &'static str {
    if asking {
        "Where should this be saved?"
    } else {
        "What do you want to build?"
    }
}

/// The line under the Start page's title.
pub fn start_hint(asking: bool) -> &'static str {
    if asking {
        "Your new project gets a folder of its own. Keep the one below, type another place, or choose a folder. Nothing is made until you start."
    } else {
        "Choose a folder, or type a path to a new one, then tell the helper what you want."
    }
}

/// The folder box of the Start page, and the same box while it asks where to save.
pub const FOLDER_BOX: &str = "Folder path, for example ~/Projects/my-app";
pub const SAVE_FOLDER_BOX: &str = "Folder for the new project";
/// What comes before the folder in [`save_place`].
pub const SAVE_PLACE_PREFIX: &str = "The new project will be saved in ";
pub const NO_SAVE_PLACE: &str = "No folder chosen yet for the new project.";

/// Where the new project will be saved, as the folder box holds it now. What a box
/// holds is not part of what a screen reports, so a phone reads the folder here.
pub fn save_place(folder: &str) -> String {
    let folder = folder.trim();
    if folder.is_empty() {
        NO_SAVE_PLACE.into()
    } else {
        format!("{SAVE_PLACE_PREFIX}{folder}")
    }
}

/// The open project, and that pressing copies where it is.
pub fn project_label(title: &str) -> String {
    format!("Project {title}. Copy its folder path")
}

/// `Changed 2 files · +10 −3`, said after a turn that changed something.
pub fn turn_summary(files: usize, added: usize, removed: usize) -> String {
    format!(
        "Changed {files} {}{SEPARATOR}+{added} −{removed}",
        if files == 1 { "file" } else { "files" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::{CallKind, DiffLine};

    fn call(summary: &str, state: CallState) -> CodeCall {
        CodeCall {
            request: None,
            call_id: "c1".into(),
            kind: CallKind::Change,
            summary: summary.into(),
            state,
            note: None,
            output: String::new(),
            change: None,
            more_changes: Vec::new(),
        }
    }

    #[test]
    fn a_step_ends_with_its_state_even_when_its_words_hold_the_separator() {
        assert_eq!(
            step_label(&call("Edit src/lib.rs", CallState::Done)),
            "Edit src/lib.rs · Done"
        );
        let label = step_label(&call("Run a · b", CallState::Asking));
        let (what, state) = label.rsplit_once(SEPARATOR).expect("separator");
        assert_eq!((what, state), ("Run a · b", "Waiting for you"));
        // Every state has its own words: a phone tells them apart by these.
        let states = [
            CallState::Asking,
            CallState::Running,
            CallState::Background,
            CallState::Done,
            CallState::Declined,
            CallState::Refused,
            CallState::Failed,
        ];
        let words: std::collections::BTreeSet<_> = states.into_iter().map(step_state).collect();
        assert_eq!(words.len(), states.len());
        assert!(words.iter().all(|word| !word.contains(SEPARATOR)));
    }

    #[test]
    fn plan_items_read_like_steps() {
        let item = TodoItem {
            content: "Write the tests".into(),
            status: TodoStatus::InProgress,
        };
        assert_eq!(plan_label(&item), "Write the tests · Doing now");
        let words: std::collections::BTreeSet<_> = [
            TodoStatus::Pending,
            TodoStatus::InProgress,
            TodoStatus::Completed,
            TodoStatus::Cancelled,
        ]
        .into_iter()
        .map(plan_state)
        .collect();
        assert_eq!(words.len(), 4);
    }

    #[test]
    fn a_change_reads_as_marked_lines_under_its_path() {
        let change = FileChange {
            path: "src/app.rs".into(),
            created: false,
            added: 1,
            removed: 1,
            lines: vec![
                DiffLine {
                    kind: DiffLineKind::Context,
                    text: "fn main() {".into(),
                },
                DiffLine {
                    kind: DiffLineKind::Removed,
                    text: "    old();".into(),
                },
                DiffLine {
                    kind: DiffLineKind::Added,
                    text: "    new();".into(),
                },
                DiffLine {
                    kind: DiffLineKind::Gap,
                    text: String::new(),
                },
            ],
            truncated: true,
            cut: 0,
            hidden: false,
        };
        assert_eq!(
            change_text(&change),
            "Changes to src/app.rs\n  fn main() {\n−     old();\n+     new();\n⋯ \nMore lines changed than are shown here."
        );
        // Each line keeps its own text after the mark and one space, indentation included.
        let text = change_text(&FileChange {
            truncated: false,
            cut: 0,
            hidden: false,
            ..change
        });
        assert_eq!(text.lines().count(), 5);
        assert!(!text.contains(CHANGE_CUT));
    }

    #[test]
    fn questions_and_answers_share_the_heading_when_there_is_one() {
        assert_eq!(
            question_label("Framework", "Which one?"),
            "Framework: Which one?"
        );
        assert_eq!(option_label("Framework", "React"), "Framework: React");
        assert_eq!(question_label(" ", "Which one?"), "Which one?");
        assert_eq!(option_label("", "React"), "React");
    }

    #[test]
    fn the_waiting_request_is_said_in_full() {
        let request = "x".repeat(500);
        assert!(waiting_request(&request, true).contains(&request));
        assert!(waiting_request("a site", true).starts_with("The helper starts on this"));
        assert!(waiting_request("a site", false).starts_with("Open a project"));
        assert!(waiting_request("a site", false).ends_with("“a site”"));
    }

    #[test]
    fn the_start_page_says_where_a_new_project_will_be_saved() {
        // A request from chat asks where to save before anything else.
        assert_eq!(start_title(true), "Where should this be saved?");
        assert_eq!(start_title(false), "What do you want to build?");
        assert_ne!(start_hint(true), start_hint(false));
        // The folder in the box is said beside it, trimmed; an empty box says so.
        assert_eq!(
            save_place(" ~/Projects/garden-club "),
            "The new project will be saved in ~/Projects/garden-club"
        );
        assert!(save_place("~/x").starts_with(SAVE_PLACE_PREFIX));
        assert_eq!(save_place("  "), NO_SAVE_PLACE);
        assert!(!NO_SAVE_PLACE.starts_with(SAVE_PLACE_PREFIX));
        // The box and what is said about it never share a name.
        assert_ne!(NO_SAVE_PLACE, SAVE_FOLDER_BOX);
        assert_ne!(FOLDER_BOX, SAVE_FOLDER_BOX);
    }

    #[test]
    fn small_sentences() {
        assert_eq!(turn_summary(1, 3, 0), "Changed 1 file · +3 −0");
        assert_eq!(turn_summary(2, 10, 3), "Changed 2 files · +10 −3");
        assert_eq!(project_label("Shop"), "Project Shop. Copy its folder path");
        assert_eq!(file_text("a/b.rs", "x\ny"), "a/b.rs\nx\ny");
        // A large file gives one label's worth, cut on a character.
        let large = "é".repeat(crate::development::MAX_READING_CHARS + 10);
        let label = file_text("big.txt", &large);
        assert_eq!(
            label.chars().count(),
            "big.txt\n".len() + crate::development::MAX_READING_CHARS
        );
        assert_eq!(drawing_label("plan.svg"), "plan.svg, a drawing");
        assert_eq!(
            mode_chip_label("Ask first"),
            "Ask first. Choose how much the helper asks before it acts"
        );
        assert_eq!(
            mode_choice_label("Auto", "Asks for nothing."),
            "Auto: Asks for nothing."
        );
        assert_eq!(
            setting_label(SETTING_THINKING, "Think hard"),
            "How much the helper thinks: Think hard"
        );
        assert_eq!(
            chat_model_chip_label("Garden writer"),
            "Garden writer. Change the chat model"
        );
        assert_eq!(
            chat_model_chip_label(NO_CHAT_MODEL),
            "No chat model yet. Change the chat model"
        );
    }

    #[test]
    fn shared_model_names_stay_distinct_and_a_page_keeps_the_current_one() {
        let rows = [
            ("Garden writer", "Ollama"),
            ("Llama", "Kitchen"),
            ("Llama", "Field"),
            ("", "Ollama"),
            ("", ""),
        ];
        assert_eq!(
            distinct_choice_names(&rows),
            vec![
                "Garden writer".to_owned(),
                "Llama · Kitchen".to_owned(),
                "Llama · Field".to_owned(),
                "Ollama".to_owned(),
                "Unnamed model".to_owned(),
            ]
        );
        let page = model_page(40, MODEL_PAGE, Some(39));
        assert_eq!(page.len(), MODEL_PAGE + 1);
        assert_eq!(*page.last().expect("the current model"), 39);
        assert!(model_page_has_more(40, &page));
        let all = model_page(3, MODEL_PAGE, Some(1));
        assert_eq!(all, vec![0, 1, 2]);
        assert!(!model_page_has_more(3, &all));
    }

    #[test]
    fn a_very_long_step_still_says_its_state_and_is_asked_whole() {
        let mut asking = call("Run", CallState::Asking);
        asking.summary = "x".repeat(5_000);
        let label = step_label(&asking);
        assert!(label.chars().count() <= crate::development::MAX_LABEL_CHARS);
        assert!(label.ends_with("… · Waiting for you"), "{label}");
        assert_eq!(request_text(&asking), asking.summary);
        asking.summary = "é".repeat(50_000);
        let text = request_text(&asking);
        assert!(text.chars().count() <= crate::development::MAX_READING_CHARS);
        assert!(text.contains("more characters are not shown"));
    }

    #[test]
    fn a_request_cut_twice_still_says_all_that_is_missing() {
        let mut asking = call("Run", CallState::Asking);
        asking.ask_about(&"x".repeat(900_000));
        for text in [request_text(&asking), asking.asked()] {
            let shown = text.chars().filter(|c| *c == 'x').count();
            let missing = 900_000 - shown;
            assert!(text.contains(&format!("{missing} more characters are not shown")));
        }
    }
}
