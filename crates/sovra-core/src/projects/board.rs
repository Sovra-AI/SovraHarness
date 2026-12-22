//! Card numbers stay stable across moves, edits and restores. The board's own
//! revision protects an edit from racing a helper in another project chat.
use serde::{Deserialize, Serialize};

use super::{Project, ProjectBook, ProjectError, Timestamp, refuse};

const MAX_CARDS: usize = 200;
const MAX_TITLE: usize = 120;
const MAX_DETAILS: usize = 2_000;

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

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct ProjectBoard {
    pub revision: u64,
    pub cards: Vec<BoardCard>,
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
            "Give the card a one-line title of 1 to {MAX_TITLE} characters."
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
    fn card(&self, id: u64, archived: bool) -> Result<BoardCard, ProjectError> {
        self.cards
            .iter()
            .find(|c| c.id == id && c.archived == archived)
            .cloned()
            .ok_or_else(|| {
                ProjectError("That card is no longer here. Check the board and try again.".into())
            })
    }

    /// The exact card a successful save will return, without changing the board.
    pub fn preview(&self, action: &BoardAction) -> Result<BoardCard, ProjectError> {
        Ok(match *action {
            BoardAction::Add {
                ref title,
                ref details,
                column,
            } => {
                if self.cards.len() >= MAX_CARDS {
                    return refuse(format!(
                        "This board holds {MAX_CARDS} cards including archived ones. Reuse a card or start another project."
                    ));
                }
                let (title, details) = wording(title, details)?;
                let id = self
                    .cards
                    .iter()
                    .map(|c| c.id)
                    .max()
                    .unwrap_or(0)
                    .checked_add(1)
                    .ok_or_else(|| ProjectError("This board has no more card numbers.".into()))?;
                BoardCard {
                    id,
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
                    ..self.preview(&base)?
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

impl ProjectBook {
    pub fn change_board(
        &mut self,
        id: &str,
        revision: u64,
        action: BoardAction,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.change(id, now, move |project| {
            let board = &mut project.board;
            if board.revision != revision {
                return refuse("The board changed. Check the latest cards before trying again.");
            }
            let card = board.preview(&action)?;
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
}
