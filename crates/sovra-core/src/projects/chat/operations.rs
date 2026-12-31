//! Direct requests from a person in one project. These edits are deliberately
//! separate from board actions available to an AI via tools.
use crate::projects::{
    BoardAction, BoardColumn, Project, ProjectBook, ProjectError, ProjectSource, parse_reminder,
};
use crate::{LocalZone, Timestamp};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperationRequest {
    Status,
    Coding,
    Sources,
    Refresh(String),
    Archived,
    Reminders,
    Boards,
    Board(String),
    Card(u64),
    AddToBoard {
        board: String,
        task: String,
        /// Whether a time at its end is a reminder. What was added as a "card" keeps
        /// its words exactly.
        is_todo: bool,
    },
    Edit(ProjectEdit),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectEdit {
    Rename(String),
    Description(String),
    CreateBoard(String),
    RenameBoard {
        board: String,
        name: String,
    },
    /// `sure` when the person said that its tasks may go, too.
    DeleteBoard {
        board: String,
        sure: bool,
    },
    MoveToBoard {
        id: u64,
        board: String,
    },
    Source {
        name: String,
        on: bool,
    },
    Title(u64, String),
    Details(u64, String),
    Reminder(u64, Option<String>),
    Move(u64, BoardColumn),
    Archive(u64),
    Restore(u64),
}

fn strip<'a>(text: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    prefixes.iter().find_map(|prefix| {
        text.get(..prefix.len())?
            .eq_ignore_ascii_case(prefix)
            .then(|| text[prefix.len()..].trim())
    })
}

/// A request without its "please", in front or at the end. After a colon stand the
/// person's own words, which stay as they are.
pub(super) fn without_please(text: &str) -> &str {
    let text = text.trim();
    let text = strip(text, &["please "]).unwrap_or(text);
    if text.contains([':', '\n']) {
        return text;
    }
    let end = text.trim_end_matches(['.', '!']);
    end.len()
        .checked_sub(" please".len())
        .filter(|at| {
            end.get(*at..)
                .is_some_and(|word| word.eq_ignore_ascii_case(" please"))
        })
        .and_then(|at| end.get(..at))
        .map_or(text, |rest| rest.trim_end_matches([',', ' ']))
}

fn card_number(text: &str) -> Option<(u64, &str)> {
    let number = if let Some(after) = strip(text, &["card ", "task ", "to-do ", "todo "]) {
        after.strip_prefix('#').unwrap_or(after)
    } else {
        text.strip_prefix('#')?
    };
    let end = number.find([' ', ':']).unwrap_or(number.len());
    if !number[..end].bytes().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let id = number[..end].parse().ok()?;
    Some((id, number[end..].trim()))
}

fn column(text: &str) -> Option<BoardColumn> {
    match text.to_ascii_lowercase().as_str() {
        "to do" | "todo" | "to-do" | "open" => Some(BoardColumn::ToDo),
        "in progress" | "started" => Some(BoardColumn::InProgress),
        "done" | "complete" | "completed" => Some(BoardColumn::Done),
        _ => None,
    }
}

fn edit_card(text: &str) -> Option<ProjectEdit> {
    let (command, rest) = text.split_once(' ')?;
    let command = command.to_ascii_lowercase();
    if command == "move" && strip(rest, &["card "]).is_some() {
        // Keep the existing "Move card 1 to Done" route, and handle cross-board moves.
        if let Some(after) = strip(rest, &["card "])
            && let Some((id, tail)) = card_number(after)
            && let Some(board) = strip(tail, &["to board "])
            && !board.is_empty()
        {
            return Some(ProjectEdit::MoveToBoard {
                id,
                board: board.into(),
            });
        }
        return None;
    }
    // A task is put away, never lost: the answer says how it comes back.
    if matches!(command.as_str(), "delete" | "remove")
        && let Some((id, "")) = card_number(rest.trim_end_matches(['.', '!']).trim_end())
    {
        return Some(ProjectEdit::Archive(id));
    }
    let details = strip(rest, &["details for ", "details on "]);
    // Keep punctuation when it is part of a title or a description.
    let trimmed = rest.trim_end_matches(['.', '!']).trim_end();
    let rest = match command.as_str() {
        "rename" | "edit" => rest,
        "set" => details.or_else(|| {
            strip(
                trimmed,
                &[
                    "reminder for ",
                    "a reminder for ",
                    "reminder on ",
                    "a reminder on ",
                ],
            )
        })?,
        "clear" | "remove" => strip(trimmed, &["reminder for ", "reminder on "])?,
        "remind" => strip(trimmed, &["me about ", "me to do "])?,
        _ => trimmed,
    };
    let (id, tail) = card_number(rest)?;
    match command.as_str() {
        "archive" if tail.is_empty() => Some(ProjectEdit::Archive(id)),
        "restore" | "unarchive" if tail.is_empty() => Some(ProjectEdit::Restore(id)),
        "start" if tail.is_empty() => Some(ProjectEdit::Move(id, BoardColumn::InProgress)),
        "reopen" if tail.is_empty() => Some(ProjectEdit::Move(id, BoardColumn::ToDo)),
        "finish" | "complete" | "done" if tail.is_empty() => {
            Some(ProjectEdit::Move(id, BoardColumn::Done))
        }
        "mark" | "move" => {
            if let Some(board) = strip(tail, &["to board "])
                && !board.is_empty()
            {
                return Some(ProjectEdit::MoveToBoard {
                    id,
                    board: board.into(),
                });
            }
            let status = strip(tail, &["as ", "to "]).unwrap_or(tail);
            Some(ProjectEdit::Move(id, column(status)?))
        }
        "rename" | "edit" => {
            let name = strip(tail, &["to ", ":"])?;
            Some(ProjectEdit::Title(id, name.into()))
        }
        "set" if details.is_some() => {
            let details = strip(tail, &["to ", ":"]).filter(|s| !s.is_empty())?;
            Some(ProjectEdit::Details(id, details.into()))
        }
        "set" | "remind" => {
            let time = strip(tail, &["to ", ":"]).unwrap_or(tail);
            Some(ProjectEdit::Reminder(id, Some(time.into())))
        }
        "clear" | "remove" if tail.is_empty() => Some(ProjectEdit::Reminder(id, None)),
        _ => None,
    }
}

/// A new board, or another name for one, or its end.
fn edit_board(text: &str) -> Option<ProjectEdit> {
    if let Some(rest) = strip(
        text,
        &[
            "create board",
            "create a board",
            "create a new board",
            "make board",
            "make a board",
            "make a new board",
            "new board",
            "add board",
            "add a board",
            "add a new board",
        ],
    ) {
        // After a colon stands the name, whatever it is.
        if let Some(name) = rest.strip_prefix(':') {
            let name = bare(name);
            return (!name.is_empty()).then(|| ProjectEdit::CreateBoard(name.into()));
        }
        let name = strip(rest, &["called ", "named "]).unwrap_or(rest);
        return only_a_name(name).map(|name| ProjectEdit::CreateBoard(name.into()));
    }
    if let Some(rest) = strip(text, &["rename "]) {
        let at = rest.to_ascii_lowercase().find(" to ")?;
        let (board, name) = (the_board(&rest[..at])?, bare(&rest[at + 4..]));
        return (!board.is_empty() && !name.is_empty()).then(|| ProjectEdit::RenameBoard {
            board: board.into(),
            name: name.into(),
        });
    }
    let rest = strip(text, &["delete ", "remove "])?;
    let rest = rest.trim_end_matches(['.', '!']);
    let (board, sure) = match rest.len().checked_sub(AND_ITS_TASKS.len()) {
        Some(at)
            if rest
                .get(at..)
                .is_some_and(|end| end.eq_ignore_ascii_case(AND_ITS_TASKS)) =>
        {
            (&rest[..at], true)
        }
        _ => (rest, false),
    };
    the_board(board).map(|board| ProjectEdit::DeleteBoard {
        board: board.into(),
        sure,
    })
}

/// Which board is meant by "board Design", "the board “Design”" or "the Design board".
pub(super) fn the_board(rest: &str) -> Option<&str> {
    if let Some(name) = strip(rest, &["board ", "the board "]) {
        let name = bare(name);
        return (!name.is_empty()).then_some(name);
    }
    let rest = rest.trim().trim_end_matches(['.', '!']);
    let name = rest
        .len()
        .checked_sub(" board".len())
        .filter(|at| {
            rest.get(*at..)
                .is_some_and(|end| end.eq_ignore_ascii_case(" board"))
        })
        .and_then(|at| rest.get(..at))?;
    let name = strip(name, &["the ", "my ", "our "]).unwrap_or(name);
    if let Some(name) = quoted(name) {
        return (!name.is_empty()).then_some(name);
    }
    // "The task on the Design board" and "the project board" are something else.
    let lower = name.to_lowercase();
    let other = [" on ", " from ", " in ", " to ", " of "]
        .iter()
        .any(|word| lower.contains(word))
        || [
            "the", "my", "our", "a", "this", "that", "new", "task", "project", "kanban",
        ]
        .contains(&lower.as_str());
    if other { None } else { only_a_name(name) }
}

const AND_ITS_TASKS: &str = " and its tasks";

/// What stands between quotes, if that is all there is.
fn quoted(name: &str) -> Option<&str> {
    let name = name.trim().trim_end_matches(['.', '!']);
    [('“', '”'), ('"', '"'), ('\'', '\''), ('‘', '’')]
        .into_iter()
        .find_map(|(open, close)| name.strip_prefix(open)?.strip_suffix(close))
        .map(str::trim)
}

/// A name without the quotes a person may put around it.
fn bare(name: &str) -> &str {
    quoted(name).unwrap_or_else(|| name.trim())
}

/// The name, if a request ends with one and says no more. "For the garden" and
/// "Design with two tasks" are for the helper to understand.
pub(super) fn only_a_name(rest: &str) -> Option<&str> {
    if let Some(name) = quoted(rest) {
        return (!name.is_empty()).then_some(name);
    }
    let name = rest.trim().trim_end_matches(['.', '!']).trim_end();
    let lower = name.to_lowercase();
    let more = ["for ", "with ", "to ", "in ", "on ", "and ", "from ", "of "]
        .iter()
        .any(|word| lower.starts_with(word))
        || [" and ", " with ", " then ", ",", ":", ". "]
            .iter()
            .any(|part| lower.contains(part));
    (!name.is_empty() && !more).then_some(name)
}

/// Match complete instructions only. Names are display labels, never paths
/// from the prompt, and card numbers are stable across edits and moves.
pub fn operation_request(text: &str) -> Option<OperationRequest> {
    let text = without_please(text);
    let query = text.trim_end_matches(['?', '!', '.']).trim_end();
    let lower = query.to_ascii_lowercase();
    let subject = strip(&lower, &["show ", "list ", "view "]).unwrap_or(&lower);
    let subject = subject.strip_prefix("the ").unwrap_or(subject);
    match subject {
        "project status"
        | "project details"
        | "project description"
        | "project instructions"
        | "project summary"
        | "status report" => return Some(OperationRequest::Status),
        "coding projects" | "linked coding projects" | "code links" => {
            return Some(OperationRequest::Coding);
        }
        "sources" | "project sources" | "all sources" => return Some(OperationRequest::Sources),
        "archived cards" | "archived tasks" | "archived todos" | "archived to-dos" => {
            return Some(OperationRequest::Archived);
        }
        "reminders" | "upcoming reminders" | "project reminders" => {
            return Some(OperationRequest::Reminders);
        }
        "boards" | "all boards" | "project boards" => {
            return Some(OperationRequest::Boards);
        }
        _ => {}
    }
    if let Some((id, "")) = card_number(subject) {
        return Some(OperationRequest::Card(id));
    }
    if let Some(board) = strip(query, &["show ", "list ", "view "])
        .and_then(the_board)
        .filter(|name| !name.eq_ignore_ascii_case("cards") && !name.eq_ignore_ascii_case("tasks"))
    {
        return Some(OperationRequest::Board(board.into()));
    }
    if text.ends_with('?') {
        return None;
    }
    if let Some((head, body)) = text.split_once(':') {
        let task = body.trim();
        if !task.is_empty() && !task.contains('\n') {
            if let Some(board) = strip(head.trim(), &["add card to ", "add a card to "])
                && !board.is_empty()
            {
                return Some(OperationRequest::AddToBoard {
                    board: the_board(board).unwrap_or(board).into(),
                    task: task.into(),
                    is_todo: false,
                });
            }
            if let Some(board) = strip(
                head.trim(),
                &[
                    "add task to ",
                    "add a task to ",
                    "add todo to ",
                    "add a todo to ",
                    "add to-do to ",
                    "add a to-do to ",
                ],
            ) && !board.is_empty()
            {
                return Some(OperationRequest::AddToBoard {
                    board: the_board(board).unwrap_or(board).into(),
                    task: task.into(),
                    is_todo: true,
                });
            }
        }
    }
    if let Some(about) = strip(
        text,
        &[
            "set project description:",
            "set project description to ",
            "set project instructions:",
            "set project instructions to ",
            "set project about:",
        ],
    ) && !about.is_empty()
    {
        return Some(OperationRequest::Edit(ProjectEdit::Description(
            about.into(),
        )));
    }
    if text.contains(['\r', '\n']) {
        return None;
    }
    if let Some(edit) = edit_board(text) {
        return Some(OperationRequest::Edit(edit));
    }
    if let Some(name) = strip(
        text,
        &[
            "rename project to ",
            "rename this project to ",
            "rename project:",
        ],
    ) {
        return Some(OperationRequest::Edit(ProjectEdit::Rename(name.into())));
    }
    for (on, commands) in [
        (
            true,
            ["turn on source ", "enable source ", "switch on source "],
        ),
        (
            false,
            ["turn off source ", "disable source ", "switch off source "],
        ),
    ] {
        if let Some(name) = strip(text, &commands) {
            return Some(OperationRequest::Edit(ProjectEdit::Source {
                name: name.into(),
                on,
            }));
        }
    }
    if let Some(name) = strip(
        text,
        &["refresh source ", "reindex source ", "rescan source "],
    ) {
        return Some(OperationRequest::Refresh(name.into()));
    }
    edit_card(text).map(OperationRequest::Edit)
}

impl Project {
    /// The project can include folders with the same last component. In
    /// that case use the project page rather than guessing which to change.
    pub fn named_source(&self, label: &str) -> Result<&ProjectSource, ProjectError> {
        let name = label.to_lowercase();
        let mut found = self
            .sources
            .iter()
            .filter(|source| source.label().to_lowercase() == name);
        let item = found.next().ok_or_else(|| {
            ProjectError(
                "I couldn’t find that source here. Try “Show sources” and copy its name.".into(),
            )
        })?;
        if found.next().is_some() {
            return Err(ProjectError(
                "More than one source has that name. Choose the one you want on the project page."
                    .into(),
            ));
        }
        Ok(item)
    }

    pub fn named_board(&self, label: &str) -> Result<&crate::projects::ProjectBoard, ProjectError> {
        // "The Main board" is the board called "Main board" as well as one called "Main".
        let matches = [
            Some(label.trim().to_owned()),
            Some(format!("{} board", label.trim())),
            label
                .trim()
                .to_lowercase()
                .strip_suffix(" board")
                .map(ToOwned::to_owned),
        ]
        .into_iter()
        .flatten()
        .map(|name| self.board_by_name(&name))
        .find(|found| !found.is_empty())
        .unwrap_or_default();
        match matches.as_slice() {
            [board] => Ok(*board),
            [] => Err(ProjectError(
                "I couldn’t find that board here. Try “Show boards” to see the board names.".into(),
            )),
            _ => Err(ProjectError(
                "More than one board has that name. Choose the one you want on the project page."
                    .into(),
            )),
        }
    }
}

impl ProjectEdit {
    /// What the person is asked before this is done, if it takes something away
    /// that can't be brought back.
    pub fn asks_first(&self, project: &Project) -> Result<Option<String>, ProjectError> {
        let Self::DeleteBoard { board, sure: false } = self else {
            return Ok(None);
        };
        let board = project.named_board(board)?;
        let tasks = match board.cards.len() {
            0 => return Ok(None),
            1 => "a task, which goes".to_owned(),
            count => format!("{count} tasks, which go"),
        };
        Ok(Some(format!(
            "“{0}” has {tasks} with it and can’t be brought back. To go on, type “Delete board {0}{AND_ITS_TASKS}”.",
            board.name
        )))
    }

    /// Only a current project snapshot can supply the parts of a card that
    /// are being kept. No edited field overrides a newer change.
    pub fn apply(
        &self,
        book: &mut ProjectBook,
        project: &Project,
        now: Timestamp,
        zone: &LocalZone,
    ) -> Result<Project, ProjectError> {
        let key = &project.id;
        let project = book
            .get(key)
            .filter(|p| p.is_active() && p.revision == project.revision)
            .ok_or_else(|| {
                ProjectError("This project changed. Check the latest version and try again.".into())
            })?;
        let card_by_id = |id| {
            project
                .find_card(id)
                .filter(|(_, c)| !c.archived)
                .ok_or_else(|| {
                    ProjectError(
                        "I couldn’t find that task. Try “Show boards” or “List archived tasks”."
                            .into(),
                    )
                })
        };
        let (board_id, board_rev, action) = match self {
            Self::Rename(name) => return book.rename(key, name, now),
            Self::Description(about) => return book.set_about(key, about, now),
            Self::CreateBoard(name) => {
                let board_id = project.fresh_board_id(now);
                let color_index = u8::try_from(
                    project.board_count() % usize::from(crate::projects::BOARD_COLOR_COUNT),
                )
                .unwrap_or(0);
                return book.create_board(key, &board_id, name, color_index, now);
            }
            Self::RenameBoard { board, name } => {
                let board = project.named_board(board)?;
                let (id, colour) = (board.id.clone(), board.color_index);
                return book.rename_board(key, &id, name, colour, now);
            }
            Self::DeleteBoard { board, .. } => {
                if let Some(question) = self.asks_first(project)? {
                    return Err(ProjectError(question));
                }
                let id = project.named_board(board)?.id.clone();
                return book.delete_board(key, &id, now);
            }
            Self::MoveToBoard { id, board } => {
                let (from_id, from_rev, to_id, column) = {
                    let (from_board, card) = card_by_id(*id)?;
                    let to_board = project.named_board(board)?;
                    (
                        from_board.id.clone(),
                        from_board.revision,
                        to_board.id.clone(),
                        card.column,
                    )
                };
                return book.move_card_to_board(key, &from_id, from_rev, *id, &to_id, column, now);
            }
            Self::Source { name, on } => {
                let path = project.named_source(name)?.path.clone();
                return book.set_source_on(key, &path, *on, now);
            }
            Self::Archive(id) => {
                let (board, _) = card_by_id(*id)?;
                (
                    Some(board.id.clone()),
                    board.revision,
                    BoardAction::Archive { id: *id },
                )
            }
            Self::Restore(id) => {
                let (board, _) = project
                    .find_card(*id)
                    .filter(|(_, c)| c.archived)
                    .ok_or_else(|| {
                        ProjectError(
                            "I couldn’t find that archived task. Try “List archived tasks”.".into(),
                        )
                    })?;
                (
                    Some(board.id.clone()),
                    board.revision,
                    BoardAction::Restore { id: *id },
                )
            }
            Self::Move(id, column) => {
                let (board, _) = card_by_id(*id)?;
                (
                    Some(board.id.clone()),
                    board.revision,
                    BoardAction::Move {
                        id: *id,
                        column: *column,
                    },
                )
            }
            Self::Title(id, title) => {
                let (board, card) = card_by_id(*id)?;
                (
                    Some(board.id.clone()),
                    board.revision,
                    BoardAction::Edit {
                        id: *id,
                        title: title.clone(),
                        details: card.details.clone(),
                    },
                )
            }
            Self::Details(id, details) => {
                let (board, card) = card_by_id(*id)?;
                (
                    Some(board.id.clone()),
                    board.revision,
                    BoardAction::Edit {
                        id: *id,
                        title: card.title.clone(),
                        details: details.clone(),
                    },
                )
            }
            Self::Reminder(id, time) => {
                let (board, card) = card_by_id(*id)?;
                if time.is_some() && card.column == BoardColumn::Done {
                    return Err(ProjectError(
                        "This task is done. Reopen it before setting a reminder.".into(),
                    ));
                }
                let reminder = time
                    .as_deref()
                    .map(|t| parse_reminder(t, now, zone))
                    .transpose()?;
                (
                    Some(board.id.clone()),
                    board.revision,
                    BoardAction::SetTask {
                        id: Some(*id),
                        title: card.title.clone(),
                        details: card.details.clone(),
                        column: card.column,
                        reminder,
                    },
                )
            }
        };
        book.change_board_in(key, board_id.as_deref(), board_rev, action, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::SourceKind;

    fn edit(text: &str) -> ProjectEdit {
        let Some(OperationRequest::Edit(edit)) = operation_request(text) else {
            panic!("Expected project edit for {text}")
        };
        edit
    }

    #[test]
    fn only_whole_commands_edit_a_project() {
        for text in [
            "How to archive card 1?",
            "Do not archive card 1",
            "Archive card 1?",
            "Archive card 1 if Sam approves",
            "Archive all cards",
            "Archive card 1\nRestore card 2",
            "Remove cards from the board",
            "Which files did we turn off?",
            "What is the project description?",
            "Show project status in Budget",
            "Start task 1 when Malik gets here",
            "Mark card 1 done or add a note",
            "Complete card 1 in the other project",
            "Restore #+1",
            "Rename card 1 without changing anything",
            "🗂️ Notes",
        ] {
            assert_eq!(operation_request(text), None, "{text}");
        }
        for (text, request) in [
            ("Show archived cards", OperationRequest::Archived),
            ("List project reminders", OperationRequest::Reminders),
            ("Show linked coding projects", OperationRequest::Coding),
            ("Show sources", OperationRequest::Sources),
            ("Please show the project status.", OperationRequest::Status),
            (
                "Refresh source Quotes.pdf",
                OperationRequest::Refresh("Quotes.pdf".into()),
            ),
            ("Show task #3", OperationRequest::Card(3)),
            ("List the project details?", OperationRequest::Status),
        ] {
            assert_eq!(operation_request(text), Some(request), "{text}");
        }
    }

    #[test]
    fn editing_the_board_preserves_other_fields_and_checks_revisions() {
        let now = Timestamp(0);
        let zone = LocalZone::utc();
        let mut book = ProjectBook::default();
        book.create("p", "Kitchen", now).unwrap();
        let original = book
            .change_board(
                "p",
                0,
                BoardAction::Add {
                    title: "Taps".into(),
                    details: "Check sizes".into(),
                    column: BoardColumn::ToDo,
                },
                now,
            )
            .unwrap();
        let mut p = original.clone();
        for text in [
            "Start card #1.",
            "Set a reminder on card 1 tomorrow at 9am.",
            "Please rename todo 1 to Ask Malik",
            "Set details for task 1: Include VAT",
            "Archive card 1",
            "Restore card 1",
        ] {
            p = edit(text).apply(&mut book, &p, now, &zone).unwrap();
        }
        let card = &p.board.cards[0];
        assert_eq!(card.id, 1);
        assert_eq!(card.title, "Ask Malik");
        assert_eq!(card.details, "Include VAT");
        assert_eq!(card.column, BoardColumn::InProgress);
        assert!(!card.archived);
        assert_eq!(String::from(card.reminder.unwrap()), "1970-01-02T09:00");
        assert!(
            edit("Complete task 1")
                .apply(&mut book, &original, now, &zone)
                .is_err()
        );
        assert!(
            edit("Set reminder for card 1 at 25:20")
                .apply(&mut book, &p, now, &zone)
                .is_err()
        );
        assert_eq!(book.get("p"), Some(&p));
        p = edit("Clear reminder for card 1")
            .apply(&mut book, &p, now, &zone)
            .unwrap();
        p = edit("Mark card 1 as done")
            .apply(&mut book, &p, now, &zone)
            .unwrap();
        assert_eq!(p.board.cards[0].column, BoardColumn::Done);
        assert_eq!(p.board.cards[0].reminder, None);
        assert!(
            edit("Remind me about card 1 at 10am")
                .apply(&mut book, &p, now, &zone)
                .is_err()
        );
        p = edit("Reopen task 1")
            .apply(&mut book, &p, now, &zone)
            .unwrap();
        assert_eq!(p.board.cards[0].column, BoardColumn::ToDo);
    }

    #[test]
    fn keep_punctuation_in_project_and_card_text() {
        for text in [
            "Set project description to Plan it!",
            "Set project instructions: Plan it!",
        ] {
            assert_eq!(edit(text), ProjectEdit::Description("Plan it!".into()));
        }
        assert_eq!(
            edit("Rename project to Kitchen 2.0"),
            ProjectEdit::Rename("Kitchen 2.0".into())
        );
        assert_eq!(
            edit("Set details for card 1: Ask Malik."),
            ProjectEdit::Details(1, "Ask Malik.".into())
        );
        assert_eq!(
            edit("Rename card 1 to It's done!"),
            ProjectEdit::Title(1, "It's done!".into())
        );
        assert_eq!(edit("Archive card 1!"), ProjectEdit::Archive(1));
        assert_eq!(edit("Delete task 14"), ProjectEdit::Archive(14));
        assert_eq!(edit("Please remove task #14."), ProjectEdit::Archive(14));
        assert_eq!(
            edit("Remove reminder for task 1"),
            ProjectEdit::Reminder(1, None)
        );
    }

    #[test]
    fn changing_sources_accepts_one_exact_label_in_the_current_project_only() {
        let now = Timestamp(0);
        let zone = LocalZone::utc();
        let mut book = ProjectBook::default();
        let folder = |path: &str| ProjectSource {
            kind: SourceKind::Folder,
            path: path.into(),
            on: true,
            shared: false,
        };
        book.create("p", "Kitchen", now).unwrap();
        book.create("q", "Bedroom", now).unwrap();
        let other = book
            .add_sources("q", None, vec![folder("/bedroom/Quotes")], now)
            .unwrap();
        let p = book
            .add_sources("p", None, vec![folder("/home/Quotes")], now)
            .unwrap();
        let off = edit("Turn off source quotes")
            .apply(&mut book, &p, now, &zone)
            .unwrap();
        assert_eq!(off.in_use(), 0);
        assert!(off.named_source("/home/Quotes").is_err());
        assert_eq!(book.get("q"), Some(&other));
        let ambiguous = book
            .add_sources("p", None, vec![folder("/office/Quotes")], now)
            .unwrap();
        assert!(
            edit("Enable source Quotes")
                .apply(&mut book, &ambiguous, now, &zone)
                .is_err()
        );
        assert_eq!(book.get("p"), Some(&ambiguous));
    }

    #[test]
    fn multi_board_chat_commands_parse_and_move_without_breaking_plain_todos() {
        let now = Timestamp(100);
        let zone = LocalZone::utc();
        assert_eq!(
            operation_request("Show boards"),
            Some(OperationRequest::Boards)
        );
        assert_eq!(
            operation_request("Show board Design"),
            Some(OperationRequest::Board("Design".into()))
        );
        assert_eq!(operation_request("Show board"), None);
        assert_eq!(
            operation_request("Add todo to call Malik tomorrow at 9am"),
            None
        );
        assert_eq!(
            operation_request("Add todo to Design: Call Malik tomorrow at 9am"),
            Some(OperationRequest::AddToBoard {
                board: "Design".into(),
                task: "Call Malik tomorrow at 9am".into(),
                is_todo: true,
            })
        );
        assert_eq!(
            operation_request("Add card to Launch: Publish notes"),
            Some(OperationRequest::AddToBoard {
                board: "Launch".into(),
                task: "Publish notes".into(),
                is_todo: false,
            })
        );
        assert_eq!(
            edit("Create board: Design"),
            ProjectEdit::CreateBoard("Design".into())
        );
        assert_eq!(
            edit("New board Launch"),
            ProjectEdit::CreateBoard("Launch".into())
        );
        assert_eq!(
            edit("Move card #1 to board Design"),
            ProjectEdit::MoveToBoard {
                id: 1,
                board: "Design".into(),
            }
        );

        let mut book = ProjectBook::default();
        let p = book.create("p", "Kitchen", now).unwrap();
        let p = edit("Create board: Design")
            .apply(&mut book, &p, now, &zone)
            .unwrap();
        assert_eq!(p.board_count(), 2);
        let p = book
            .change_board(
                "p",
                0,
                BoardAction::Add {
                    title: "Wireframe".into(),
                    details: String::new(),
                    column: BoardColumn::ToDo,
                },
                now,
            )
            .unwrap();
        let p = edit("Move card #1 to board Design")
            .apply(&mut book, &p, now, &zone)
            .unwrap();
        assert_eq!(p.board.cards, []);
        assert_eq!(p.board_by_name("Design")[0].cards[0].id, 1);
        // What the empty first board offers to type names it with its last word.
        for (typed, board) in [
            ("Main", "Main board"),
            ("main board", "Main board"),
            ("Design", "Design"),
            ("Design board", "Design"),
        ] {
            assert_eq!(p.named_board(typed).unwrap().name, board, "{typed}");
        }
        assert!(p.named_board("Garden board").is_err());
        assert!(p.named_board("board").is_err());
    }

    #[test]
    fn a_board_is_made_renamed_and_deleted_in_a_persons_own_words() {
        let edit = |text: &str| match operation_request(text) {
            Some(OperationRequest::Edit(edit)) => Some(edit),
            _ => None,
        };
        let new = |name: &str| Some(ProjectEdit::CreateBoard(name.into()));
        for (typed, name) in [
            ("Create board: Design", "Design"),
            ("Create board Design", "Design"),
            ("Please create a board called Garden.", "Garden"),
            (
                "Make a new board named “Sun, moon and stars”",
                "Sun, moon and stars",
            ),
            ("New board: Paint with Alex", "Paint with Alex"),
        ] {
            assert_eq!(edit(typed), new(name), "{typed}");
        }
        // More than a name is left to the helper.
        for typed in [
            "Create a board for the garden",
            "Please make a new board for the party and put two tasks on it: a band, balloons.",
            "Create a board called Garden and add two tasks",
            "Make a board with my open tasks",
            "Should I create a board Design?",
        ] {
            assert_eq!(edit(typed), None, "{typed}");
        }
        assert_eq!(
            edit("Rename board Design to Layout"),
            Some(ProjectEdit::RenameBoard {
                board: "Design".into(),
                name: "Layout".into()
            })
        );
        for (typed, sure) in [
            ("Delete board Design", false),
            ("Delete the board “Design” and its tasks.", true),
        ] {
            assert_eq!(
                edit(typed),
                Some(ProjectEdit::DeleteBoard {
                    board: "Design".into(),
                    sure
                }),
                "{typed}"
            );
        }
        assert_eq!(edit("Delete board"), None);
        assert_eq!(
            edit("Rename the Design board to Layout, please."),
            edit("Rename board Design to Layout")
        );
        assert_eq!(edit("Create board Garden please"), new("Garden"));
        assert_eq!(edit("Create board: Garden please"), new("Garden please"));
        // The name may stand before the word.
        let delete = |board: &str, sure| {
            Some(ProjectEdit::DeleteBoard {
                board: board.into(),
                sure,
            })
        };
        assert_eq!(
            edit("Delete the opening party board"),
            delete("opening party", false)
        );
        assert_eq!(
            edit("Remove my “Sun, moon” board and its tasks"),
            delete("Sun, moon", true)
        );
        assert_eq!(
            edit("Rename the Design board to Layout"),
            Some(ProjectEdit::RenameBoard {
                board: "Design".into(),
                name: "Layout".into()
            })
        );
        for typed in [
            "Delete the tiles task on the Design board",
            "Delete the board",
            "Delete my board",
            "Delete all tasks from the Design board",
            "Delete the Design and Garden board",
            "Rename task 1 on the Design board to Sketch",
        ] {
            assert!(
                !matches!(
                    edit(typed),
                    Some(ProjectEdit::DeleteBoard { .. } | ProjectEdit::RenameBoard { .. })
                ),
                "{typed}"
            );
        }
        for typed in [
            "Add a task to the Design board: Sketch",
            "Add task to Design: Sketch",
        ] {
            assert_eq!(
                operation_request(typed),
                Some(OperationRequest::AddToBoard {
                    board: "Design".into(),
                    task: "Sketch".into(),
                    is_todo: true
                }),
                "{typed}"
            );
        }
        for (typed, board) in [
            ("Show board Design", Some("Design")),
            ("Show the Opening party board", Some("Opening party")),
            ("Show the project board", None),
            ("Show board", None),
        ] {
            let shown = match operation_request(typed) {
                Some(OperationRequest::Board(name)) => Some(name),
                _ => None,
            };
            assert_eq!(shown.as_deref(), board, "{typed}");
        }
    }

    #[test]
    fn a_board_with_tasks_is_deleted_only_when_the_person_says_so() {
        let mut book = ProjectBook::default();
        let zone = LocalZone::utc();
        book.create("k", "Kitchen", Timestamp(1)).unwrap();
        book.create_board("k", "d", "Design", 1, Timestamp(2))
            .unwrap();
        let add = BoardAction::Add {
            title: "Sketch".into(),
            details: String::new(),
            column: BoardColumn::ToDo,
        };
        let project = book
            .change_board_in("k", Some("d"), 0, add, Timestamp(3))
            .unwrap();
        let delete = |sure| ProjectEdit::DeleteBoard {
            board: "design".into(),
            sure,
        };
        let question = delete(false).asks_first(&project).unwrap().unwrap();
        assert!(
            question.contains("Delete board Design and its tasks"),
            "{question}"
        );
        assert!(
            delete(false)
                .apply(&mut book, &project, Timestamp(4), &zone)
                .is_err()
        );
        assert_eq!(book.get("k").unwrap().board_count(), 2);
        assert_eq!(delete(true).asks_first(&project).unwrap(), None);
        let project = delete(true)
            .apply(&mut book, &project, Timestamp(5), &zone)
            .unwrap();
        assert_eq!(project.board_count(), 1);
        // An empty one has nothing to lose.
        let project = book
            .create_board("k", "e", "Design", 1, Timestamp(6))
            .unwrap();
        assert_eq!(delete(false).asks_first(&project).unwrap(), None);
    }
}
