//! Card numbers stay stable across moves, edits and restores. The board's own
//! revision protects an edit from racing a helper in another project chat.
use serde::{Deserialize, Serialize};

use super::{Project, ProjectBook, ProjectError, Timestamp, refuse, valid_id};

pub const DEFAULT_BOARD_ID: &str = "main";
pub const DEFAULT_BOARD_NAME: &str = "Main board";
pub const MAX_BOARDS: usize = 20;
pub const MAX_BOARD_NAME: usize = 60;
pub const BOARD_COLOR_COUNT: u8 = 6;
const MAX_CARDS: usize = 200;
const MAX_TITLE: usize = 120;
const MAX_DETAILS: usize = 2_000;

fn default_board_id() -> String {
    DEFAULT_BOARD_ID.to_owned()
}

fn default_board_name() -> String {
    DEFAULT_BOARD_NAME.to_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardColumn {
    ToDo,
    InProgress,
    Done,
}

impl BoardColumn {
    pub const ALL: [Self; 3] = [Self::ToDo, Self::InProgress, Self::Done];

    pub fn label(self) -> &'static str {
        match self {
            Self::ToDo => "To do",
            Self::InProgress => "In progress",
            Self::Done => "Done",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct BoardCard {
    pub id: u64,
    pub title: String,
    pub details: String,
    pub column: BoardColumn,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminder: Option<crate::LocalTime>,
    pub archived: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ProjectBoard {
    #[serde(default = "default_board_id")]
    pub id: String,
    #[serde(default = "default_board_name")]
    pub name: String,
    #[serde(default)]
    pub color_index: u8,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub cards: Vec<BoardCard>,
}

impl Default for ProjectBoard {
    fn default() -> Self {
        Self {
            id: default_board_id(),
            name: default_board_name(),
            color_index: 0,
            revision: 0,
            cards: Vec::new(),
        }
    }
}

pub fn board_name_valid(name: &str) -> Result<String, ProjectError> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(char::is_control)
        || trimmed.chars().count() > MAX_BOARD_NAME
    {
        return refuse(format!(
            "Give the board a one-line name of 1 to {MAX_BOARD_NAME} characters."
        ));
    }
    Ok(trimmed.to_owned())
}

/// An action never selects a project. Callers must establish which project the
/// person opened, or which project owns the chat making the request.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum BoardAction {
    Add {
        title: String,
        #[serde(default)]
        details: String,
        column: BoardColumn,
    },
    Edit {
        id: u64,
        title: String,
        details: String,
    },
    SetTask {
        id: Option<u64>,
        title: String,
        details: String,
        column: BoardColumn,
        reminder: Option<crate::LocalTime>,
    },
    Move {
        id: u64,
        column: BoardColumn,
    },
    Archive {
        id: u64,
    },
    Restore {
        id: u64,
    },
}

fn wording(title: &str, details: &str) -> Result<(String, String), ProjectError> {
    let title = title.trim();
    let details = details.trim();
    if title.is_empty() || title.chars().any(char::is_control) || title.chars().count() > MAX_TITLE
    {
        return refuse(format!(
            "Give the task a one-line title of 1 to {MAX_TITLE} characters."
        ));
    }
    if details.chars().count() > MAX_DETAILS {
        return refuse(format!(
            "Use at most {MAX_DETAILS} characters for the details. Put longer text in a project note."
        ));
    }
    Ok((title.to_owned(), details.to_owned()))
}

impl ProjectBoard {
    /// How many tasks on it are still to be done.
    pub fn left(&self) -> usize {
        self.cards
            .iter()
            .filter(|card| !card.archived && card.column != BoardColumn::Done)
            .count()
    }

    /// What is left on it, in words for the end of a line.
    pub fn left_in_words(&self) -> String {
        match self.left() {
            0 if self.cards.iter().any(|card| !card.archived) => "All done".to_owned(),
            0 => "No tasks yet".to_owned(),
            1 => "1 task left".to_owned(),
            count => format!("{count} tasks left"),
        }
    }

    fn card(&self, id: u64, archived: bool) -> Result<BoardCard, ProjectError> {
        self.cards
            .iter()
            .find(|c| c.id == id && c.archived == archived)
            .cloned()
            .ok_or_else(|| {
                ProjectError("That task is no longer here. Check the board and try again.".into())
            })
    }

    /// The exact card a successful save will return, without changing the board.
    pub fn preview(&self, action: &BoardAction) -> Result<BoardCard, ProjectError> {
        let next_id = self
            .cards
            .iter()
            .map(|c| c.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| ProjectError("This board has no more task numbers.".into()))?;
        self.preview_with_next_id(action, next_id)
    }

    pub fn preview_with_next_id(
        &self,
        action: &BoardAction,
        next_id: u64,
    ) -> Result<BoardCard, ProjectError> {
        Ok(match *action {
            BoardAction::Add {
                ref title,
                ref details,
                column,
            } => {
                if self.cards.len() >= MAX_CARDS {
                    return refuse(format!(
                        "This board holds {MAX_CARDS} tasks including archived ones. Reuse a task or create another board."
                    ));
                }
                let (title, details) = wording(title, details)?;
                BoardCard {
                    id: next_id,
                    title,
                    details,
                    column,
                    reminder: None,
                    archived: false,
                }
            }
            BoardAction::Edit {
                id,
                ref title,
                ref details,
            } => {
                let (title, details) = wording(title, details)?;
                BoardCard {
                    title,
                    details,
                    ..self.card(id, false)?
                }
            }
            BoardAction::SetTask {
                id,
                ref title,
                ref details,
                column,
                reminder,
            } => {
                let base = match id {
                    Some(id) => BoardAction::Edit {
                        id,
                        title: title.clone(),
                        details: details.clone(),
                    },
                    None => BoardAction::Add {
                        title: title.clone(),
                        details: details.clone(),
                        column,
                    },
                };
                BoardCard {
                    column,
                    reminder,
                    ..self.preview_with_next_id(&base, next_id)?
                }
            }
            BoardAction::Move { id, column } => BoardCard {
                column,
                ..self.card(id, false)?
            },
            BoardAction::Archive { id } => BoardCard {
                archived: true,
                ..self.card(id, false)?
            },
            BoardAction::Restore { id } => BoardCard {
                archived: false,
                ..self.card(id, true)?
            },
        })
    }
}

impl Project {
    pub fn boards(&self) -> impl Iterator<Item = &ProjectBoard> {
        std::iter::once(&self.board).chain(self.extra_boards.iter())
    }

    pub fn board_count(&self) -> usize {
        1 + self.extra_boards.len()
    }

    pub fn board_by_id(&self, board_id: &str) -> Option<&ProjectBoard> {
        if board_id.is_empty() || board_id == self.board.id {
            Some(&self.board)
        } else {
            self.extra_boards.iter().find(|b| b.id == board_id)
        }
    }

    pub(super) fn board_by_id_mut(&mut self, board_id: &str) -> Option<&mut ProjectBoard> {
        if board_id.is_empty() || board_id == self.board.id {
            Some(&mut self.board)
        } else {
            self.extra_boards.iter_mut().find(|b| b.id == board_id)
        }
    }

    pub fn board_by_name(&self, name: &str) -> Vec<&ProjectBoard> {
        let wanted = name.trim().to_lowercase();
        self.boards()
            .filter(|b| b.name.to_lowercase() == wanted)
            .collect()
    }

    pub fn all_cards(&self) -> impl Iterator<Item = (&ProjectBoard, &BoardCard)> {
        self.boards()
            .flat_map(|board| board.cards.iter().map(move |card| (board, card)))
    }

    pub fn active_card_count(&self) -> usize {
        self.all_cards().filter(|(_, c)| !c.archived).count()
    }

    pub fn find_card(&self, card_id: u64) -> Option<(&ProjectBoard, &BoardCard)> {
        self.all_cards().find(|(_, c)| c.id == card_id)
    }

    /// An ID for a new board. The time keeps it from being the one of a board that
    /// was deleted: what was meant for that one must not end up on this one.
    pub fn fresh_board_id(&self, now: Timestamp) -> String {
        let mut number = self.board_count();
        loop {
            let id = format!("board-{}-{number}", now.millis());
            if self.board_by_id(&id).is_none() {
                return id;
            }
            number += 1;
        }
    }

    /// The number the next task gets. None is ever used twice.
    pub fn next_card_id(&self) -> Result<u64, ProjectError> {
        self.highest_card_id()
            .checked_add(1)
            .ok_or_else(|| ProjectError("This project has no more task numbers.".into()))
    }
}

impl Project {
    fn highest_card_id(&self) -> u64 {
        self.all_cards()
            .map(|(_, card)| card.id)
            .max()
            .unwrap_or(0)
            .max(self.last_task)
    }
}

impl ProjectBook {
    pub fn change_board(
        &mut self,
        id: &str,
        revision: u64,
        action: BoardAction,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.change_board_in(id, None, revision, action, now)
    }

    pub fn change_board_in(
        &mut self,
        id: &str,
        board_id: Option<&str>,
        revision: u64,
        action: BoardAction,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        let board_id = board_id.map(str::to_owned);
        self.change(id, now, move |project| {
            let next_id = project.next_card_id()?;
            let board = match board_id.as_deref() {
                None => &mut project.board,
                Some(bid) => project
                    .board_by_id_mut(bid)
                    .ok_or_else(|| ProjectError("That board is no longer here.".into()))?,
            };
            if board.revision != revision {
                return refuse("The board changed. Check its latest tasks before trying again.");
            }
            let card = board.preview_with_next_id(&action, next_id)?;
            if let Some(old) = board.cards.iter_mut().find(|old| old.id == card.id) {
                if *old == card {
                    return Ok(());
                }
                *old = card;
            } else {
                board.cards.push(card);
            }
            board.revision = board
                .revision
                .checked_add(1)
                .ok_or_else(|| ProjectError("This board cannot be updated.".into()))?;
            Ok(())
        })
    }

    pub fn create_board(
        &mut self,
        id: &str,
        board_id: &str,
        name: &str,
        color_index: u8,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        let name = board_name_valid(name)?;
        if !valid_id(board_id) {
            return refuse("That board ID could not be used.");
        }
        let board_id = board_id.to_owned();
        self.change(id, now, move |project| {
            if project.board_count() >= MAX_BOARDS {
                return refuse(format!("A project holds up to {MAX_BOARDS} boards."));
            }
            if project.boards().any(|b| b.id == board_id) {
                return refuse("A board with that ID already exists.");
            }
            let lower = name.to_lowercase();
            if project.boards().any(|b| b.name.to_lowercase() == lower) {
                return refuse(format!("A board named “{name}” already exists."));
            }
            project.extra_boards.push(ProjectBoard {
                id: board_id,
                name,
                color_index: color_index % BOARD_COLOR_COUNT,
                revision: 0,
                cards: Vec::new(),
            });
            Ok(())
        })
    }

    pub fn rename_board(
        &mut self,
        id: &str,
        board_id: &str,
        name: &str,
        color_index: u8,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        let name = board_name_valid(name)?;
        let board_id = board_id.to_owned();
        self.change(id, now, move |project| {
            if project.board_by_id(&board_id).is_none() {
                return refuse("That board is no longer here.");
            }
            let lower = name.to_lowercase();
            if project
                .boards()
                .any(|b| b.id != board_id && b.name.to_lowercase() == lower)
            {
                return refuse(format!("A board named “{name}” already exists."));
            }
            let color = color_index % BOARD_COLOR_COUNT;
            let board = project
                .board_by_id_mut(&board_id)
                .ok_or_else(|| ProjectError("That board is no longer here.".into()))?;
            if board.name == name && board.color_index == color {
                return Ok(());
            }
            board.name = name;
            board.color_index = color;
            board.revision = board
                .revision
                .checked_add(1)
                .ok_or_else(|| ProjectError("This board cannot be updated.".into()))?;
            Ok(())
        })
    }

    pub fn delete_board(
        &mut self,
        id: &str,
        board_id: &str,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        let board_id = board_id.to_owned();
        self.change(id, now, move |project| {
            if project.board_count() <= 1 {
                return refuse("A project keeps at least one board.");
            }
            let last_task = project.highest_card_id();
            if project.board.id == board_id {
                project.board = project.extra_boards.remove(0);
            } else {
                let Some(pos) = project.extra_boards.iter().position(|b| b.id == board_id) else {
                    return refuse("That board is no longer here.");
                };
                project.extra_boards.remove(pos);
            }
            project.last_task = last_task;
            // A meeting's line can become a task again.
            let left: std::collections::BTreeSet<u64> =
                project.all_cards().map(|(_, card)| card.id).collect();
            for meeting in &mut project.meetings {
                meeting.actions.retain(|made| left.contains(&made.card_id));
            }
            Ok(())
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Explicit board move parameters match the command variant"
    )]
    pub fn move_card_to_board(
        &mut self,
        id: &str,
        from_board_id: &str,
        revision: u64,
        card_id: u64,
        to_board_id: &str,
        column: BoardColumn,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        if from_board_id == to_board_id {
            return self.change_board_in(
                id,
                Some(from_board_id),
                revision,
                BoardAction::Move {
                    id: card_id,
                    column,
                },
                now,
            );
        }
        let from_id = from_board_id.to_owned();
        let to_id = to_board_id.to_owned();
        self.change(id, now, move |project| {
            let from_exists = project.board_by_id(&from_id).is_some();
            let to_exists = project.board_by_id(&to_id).is_some();
            if !from_exists || !to_exists {
                return refuse("That board is no longer here.");
            }
            let from = project
                .board_by_id(&from_id)
                .ok_or_else(|| ProjectError("That board is no longer here.".into()))?;
            if from.revision != revision {
                return refuse("The board changed. Check its latest tasks before trying again.");
            }
            let card_pos = from
                .cards
                .iter()
                .position(|c| c.id == card_id && !c.archived)
                .ok_or_else(|| {
                    ProjectError(
                        "That task is no longer here. Check the board and try again.".into(),
                    )
                })?;
            let to = project
                .board_by_id(&to_id)
                .ok_or_else(|| ProjectError("That board is no longer here.".into()))?;
            if to.cards.len() >= MAX_CARDS {
                return refuse(format!(
                    "The destination board already holds {MAX_CARDS} tasks including archived ones."
                ));
            }
            let mut card = {
                let from_mut = project
                    .board_by_id_mut(&from_id)
                    .ok_or_else(|| ProjectError("That board is no longer here.".into()))?;
                from_mut.revision = from_mut
                    .revision
                    .checked_add(1)
                    .ok_or_else(|| ProjectError("This board cannot be updated.".into()))?;
                from_mut.cards.remove(card_pos)
            };
            card.column = column;
            let to_mut = project
                .board_by_id_mut(&to_id)
                .ok_or_else(|| ProjectError("That board is no longer here.".into()))?;
            to_mut.cards.push(card);
            to_mut.revision = to_mut
                .revision
                .checked_add(1)
                .ok_or_else(|| ProjectError("This board cannot be updated.".into()))?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Timestamp = Timestamp(4321);

    fn add() -> BoardAction {
        BoardAction::Add {
            title: "  Pick tiles ".into(),
            details: "Two boxes".into(),
            column: BoardColumn::ToDo,
        }
    }

    #[test]
    fn a_number_that_went_with_its_board_is_not_given_to_another_task() {
        let mut book = ProjectBook::default();
        book.create("a", "Kitchen", NOW).unwrap();
        book.create_board("a", "design", "Design", 1, NOW).unwrap();
        book.change_board("a", 0, add(), NOW).unwrap();
        book.change_board_in("a", Some("design"), 0, add(), NOW)
            .unwrap();
        let left = book.delete_board("a", "design", NOW).unwrap();
        // It is remembered once Sovra was closed, too.
        let stored = serde_json::to_string(&left).unwrap();
        let mut book = ProjectBook::new(vec![Project::from_row(&stored).unwrap()]);
        let after = book.change_board("a", 1, add(), NOW).unwrap();
        let numbers: Vec<_> = after.board.cards.iter().map(|card| card.id).collect();
        assert_eq!(numbers, [1, 3], "#2 was the deleted one");
        assert_eq!(
            after
                .board
                .preview_with_next_id(&add(), after.next_card_id().unwrap())
                .unwrap()
                .id,
            4
        );
    }

    #[test]
    fn project_records_with_or_without_a_board_open_and_keep_stable_card_numbers() {
        let mut book = ProjectBook::default();
        let original = book.create("a", "Kitchen", NOW).unwrap();
        let mut old = serde_json::to_value(&original).unwrap();
        old.as_object_mut().unwrap().remove("board");
        assert_eq!(Project::from_row(&old.to_string()).unwrap(), original);
        book.create("b", "Bedroom", NOW).unwrap();
        let first = book.change_board("a", 0, add(), NOW).unwrap();
        assert_eq!(first.board.cards[0].title, "Pick tiles");
        assert_eq!(first.board.cards[0].column.label(), "To do");
        assert_eq!(first.board.revision, 1);
        assert_eq!(first.revision, original.revision + 1);
        book.change_board(
            "a",
            1,
            BoardAction::Edit {
                id: 1,
                title: "Buy tiles".into(),
                details: "Blue".into(),
            },
            NOW,
        )
        .unwrap();
        let movement = BoardAction::Move {
            id: 1,
            column: BoardColumn::InProgress,
        };
        book.change_board("a", 2, movement.clone(), NOW).unwrap();
        let hidden = book
            .change_board("a", 3, BoardAction::Archive { id: 1 }, NOW)
            .unwrap();
        assert!(hidden.board.cards[0].archived);
        assert!(book.change_board("a", 4, movement, NOW).is_err());
        book.change_board("a", 4, add(), NOW).unwrap();
        let restored = book
            .change_board("a", 5, BoardAction::Restore { id: 1 }, NOW)
            .unwrap();
        assert_eq!(
            restored.board.cards[0],
            BoardCard {
                id: 1,
                title: "Buy tiles".into(),
                details: "Blue".into(),
                column: BoardColumn::InProgress,
                reminder: None,
                archived: false
            }
        );
        assert_eq!(restored.board.cards[1].id, 2);
        let done = book
            .change_board(
                "a",
                6,
                BoardAction::Move {
                    id: 1,
                    column: BoardColumn::Done,
                },
                NOW,
            )
            .unwrap();
        assert_eq!(done.board.cards[0].column.label(), "Done");
        assert_eq!(
            Project::from_row(&done.row().unwrap().record_json).unwrap(),
            done
        );
        assert_eq!(book.get("b").unwrap().board, ProjectBoard::default());
    }

    #[test]
    fn conflicting_invalid_and_deleted_edits_never_replace_current_work() {
        let mut book = ProjectBook::default();
        book.create("a", "Kitchen", NOW).unwrap();
        let first = book.change_board("a", 0, add(), NOW).unwrap();
        for action in [
            BoardAction::Restore { id: 1 },
            BoardAction::Archive { id: 2 },
            BoardAction::Edit {
                id: 1,
                title: " ".into(),
                details: String::new(),
            },
            BoardAction::Edit {
                id: 1,
                title: "a\nb".into(),
                details: String::new(),
            },
            BoardAction::Edit {
                id: 1,
                title: "🍃".repeat(MAX_TITLE + 1),
                details: String::new(),
            },
            BoardAction::Edit {
                id: 1,
                title: "Example".into(),
                details: "x".repeat(MAX_DETAILS + 1),
            },
        ] {
            assert!(book.change_board("a", 1, action, NOW).is_err());
        }
        assert!(book.change_board("a", 0, add(), NOW).is_err());
        assert_eq!(book.get("a"), Some(&first));
        book.delete("a", NOW).unwrap();
        assert!(book.change_board("a", 1, add(), NOW).is_err());
        assert_eq!(book.restore("a", NOW).unwrap().board, first.board);
        let mut full = first.board;
        full.cards = vec![full.cards[0].clone(); MAX_CARDS];
        assert!(full.preview(&add()).is_err());
    }

    #[test]
    fn tool_actions_accept_no_project_selector_or_unrecognised_change() {
        let action: BoardAction =
            serde_json::from_str(r#"{"action":"move","id":1,"column":"in_progress"}"#).unwrap();
        assert_eq!(
            action,
            BoardAction::Move {
                id: 1,
                column: BoardColumn::InProgress
            }
        );
        assert!(
            serde_json::from_str::<BoardAction>(r#"{"action":"archive","id":1,"project":"other"}"#)
                .is_err()
        );
        assert!(serde_json::from_str::<BoardAction>(r#"{"action":"delete","id":1}"#).is_err());
    }

    #[test]
    fn multiple_boards_keep_global_card_ids_and_move_safely() {
        let mut book = ProjectBook::default();
        let original = book.create("a", "Kitchen", NOW).unwrap();
        // Legacy board JSON without id/name/color_index/extra_boards still deserializes cleanly.
        let mut legacy = serde_json::to_value(&original).unwrap();
        legacy.as_object_mut().unwrap().remove("extra_boards");
        let b = legacy["board"].as_object_mut().unwrap();
        b.remove("id");
        b.remove("name");
        b.remove("color_index");
        assert_eq!(Project::from_row(&legacy.to_string()).unwrap(), original);

        // Create second and third boards.
        let p = book.create_board("a", "design", "Design", 1, NOW).unwrap();
        assert_eq!(p.board_count(), 2);
        assert_eq!(p.extra_boards[0].color_index, 1);
        assert!(book.create_board("a", "dup", "design", 2, NOW).is_err());
        assert!(book.create_board("a", "design", "Other", 2, NOW).is_err());
        assert!(book.create_board("a", "bad", "  ", 0, NOW).is_err());

        // Card IDs stay globally unique across boards.
        book.change_board("a", 0, add(), NOW).unwrap();
        let p = book
            .change_board_in("a", Some("design"), 0, add(), NOW)
            .unwrap();
        assert_eq!(p.board.cards[0].id, 1);
        assert_eq!(p.board_by_id("design").unwrap().cards[0].id, 2);
        assert_eq!(p.active_card_count(), 2);

        // Rename & recolor wraps mod BOARD_COLOR_COUNT.
        let p = book
            .rename_board("a", "design", "Visual Design", 7, NOW)
            .unwrap();
        assert_eq!(p.board_by_id("design").unwrap().name, "Visual Design");
        assert_eq!(p.board_by_id("design").unwrap().color_index, 1);
        assert!(
            book.rename_board("a", "design", "Main board", 0, NOW)
                .is_err()
        );

        // Move card across boards preserving #id, rejecting stale revision.
        assert!(
            book.move_card_to_board("a", "main", 0, 1, "design", BoardColumn::InProgress, NOW)
                .is_err()
        );
        let p = book
            .move_card_to_board("a", "main", 1, 1, "design", BoardColumn::InProgress, NOW)
            .unwrap();
        assert_eq!(p.board.cards, []);
        let moved = p
            .board_by_id("design")
            .unwrap()
            .cards
            .iter()
            .find(|c| c.id == 1)
            .unwrap();
        assert_eq!(moved.column, BoardColumn::InProgress);

        // Deleting primary board promotes the next board; last board cannot be deleted.
        let p = book.delete_board("a", "main", NOW).unwrap();
        assert_eq!(p.board_count(), 1);
        assert_eq!(p.board.id, "design");
        assert!(book.delete_board("a", "design", NOW).is_err());

        // Respect MAX_BOARDS.
        for i in 1..MAX_BOARDS {
            book.create_board(
                "a",
                &format!("b{i}"),
                &format!("Board {i}"),
                u8::try_from(i).unwrap(),
                NOW,
            )
            .unwrap();
        }
        assert!(book.create_board("a", "over", "One more", 0, NOW).is_err());
    }
}
