//! Typed phone mutations and pure JSON builders for multi-board project kanban.
//!
//! Pure validation and serialization only; the runtime owns the write queue,
//! persistence, and stale-revision checks.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::LocalTime;
use crate::projects::{
    BOARD_COLOR_COUNT, BoardAction, BoardColumn, MAX_BOARDS, Project, board_name_valid, valid_id,
};

use super::WireError;

const MAX_TITLE: usize = 120;
const MAX_DETAILS: usize = 2_000;

fn default_column() -> BoardColumn {
    BoardColumn::ToDo
}

/// One validated board mutation sent by a paired phone for a single project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhoneBoardAction {
    CreateBoard {
        board_id: String,
        name: String,
        color_index: u8,
    },
    RenameBoard {
        board_id: String,
        name: String,
        color_index: u8,
    },
    DeleteBoard {
        board_id: String,
    },
    AddCard {
        board_id: String,
        revision: u64,
        title: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        details: String,
        #[serde(default = "default_column")]
        column: BoardColumn,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reminder: Option<LocalTime>,
    },
    EditCard {
        board_id: String,
        revision: u64,
        card_id: u64,
        title: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        details: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reminder: Option<LocalTime>,
    },
    MoveCard {
        board_id: String,
        revision: u64,
        card_id: u64,
        column: BoardColumn,
    },
    MoveCardToBoard {
        from_board: String,
        revision: u64,
        card_id: u64,
        to_board: String,
        column: BoardColumn,
    },
    ArchiveCard {
        board_id: String,
        revision: u64,
        card_id: u64,
        archived: bool,
    },
}

fn check_card_words(title: &str, details: &str) -> Result<(), WireError> {
    let title = title.trim();
    if title.is_empty() || title.chars().any(char::is_control) || title.chars().count() > MAX_TITLE
    {
        return Err(WireError);
    }
    if details.contains('\0') || details.chars().count() > MAX_DETAILS {
        return Err(WireError);
    }
    Ok(())
}

impl PhoneBoardAction {
    pub fn validate(&self) -> Result<(), WireError> {
        match self {
            Self::CreateBoard {
                board_id,
                name,
                color_index,
            }
            | Self::RenameBoard {
                board_id,
                name,
                color_index,
            } => {
                if !valid_id(board_id) || *color_index >= BOARD_COLOR_COUNT {
                    return Err(WireError);
                }
                board_name_valid(name).map_err(|_| WireError)?;
                Ok(())
            }
            Self::DeleteBoard { board_id } => {
                if !valid_id(board_id) {
                    return Err(WireError);
                }
                Ok(())
            }
            Self::AddCard {
                board_id,
                title,
                details,
                ..
            } => {
                if !valid_id(board_id) {
                    return Err(WireError);
                }
                check_card_words(title, details)
            }
            Self::EditCard {
                board_id,
                card_id,
                title,
                details,
                ..
            } => {
                if !valid_id(board_id) || *card_id == 0 {
                    return Err(WireError);
                }
                check_card_words(title, details)
            }
            Self::MoveCard {
                board_id, card_id, ..
            }
            | Self::ArchiveCard {
                board_id, card_id, ..
            } => {
                if !valid_id(board_id) || *card_id == 0 {
                    return Err(WireError);
                }
                Ok(())
            }
            Self::MoveCardToBoard {
                from_board,
                card_id,
                to_board,
                ..
            } => {
                if !valid_id(from_board) || !valid_id(to_board) || *card_id == 0 {
                    return Err(WireError);
                }
                Ok(())
            }
        }
    }

    /// Convert a single-board card edit into the core [`BoardAction`].
    pub fn to_board_action(&self) -> Option<(&str, u64, BoardAction)> {
        match self {
            Self::AddCard {
                board_id,
                revision,
                title,
                details,
                column,
                reminder,
            } => Some((
                board_id.as_str(),
                *revision,
                if reminder.is_some() {
                    BoardAction::SetTask {
                        id: None,
                        title: title.clone(),
                        details: details.clone(),
                        column: *column,
                        reminder: *reminder,
                    }
                } else {
                    BoardAction::Add {
                        title: title.clone(),
                        details: details.clone(),
                        column: *column,
                    }
                },
            )),
            Self::MoveCard {
                board_id,
                revision,
                card_id,
                column,
            } => Some((
                board_id.as_str(),
                *revision,
                BoardAction::Move {
                    id: *card_id,
                    column: *column,
                },
            )),
            Self::ArchiveCard {
                board_id,
                revision,
                card_id,
                archived,
            } => Some((
                board_id.as_str(),
                *revision,
                if *archived {
                    BoardAction::Archive { id: *card_id }
                } else {
                    BoardAction::Restore { id: *card_id }
                },
            )),
            Self::CreateBoard { .. }
            | Self::RenameBoard { .. }
            | Self::DeleteBoard { .. }
            | Self::EditCard { .. }
            | Self::MoveCardToBoard { .. } => None,
        }
    }
}

/// Compact board summary included in meetings responses so phones can pick a target board.
pub fn board_summaries(project: &Project) -> Vec<Value> {
    project
        .boards()
        .map(|board| {
            json!({
                "id": board.id,
                "name": board.name,
                "color_index": board.color_index,
            })
        })
        .collect()
}

/// Full multi-board snapshot returned for `project_boards` and `project_board_mutate`.
pub fn project_boards(project: &Project) -> Value {
    let boards: Vec<Value> = project
        .boards()
        .map(|board| {
            let cards: Vec<Value> = board
                .cards
                .iter()
                .map(|card| {
                    let mut row = json!({
                        "id": card.id,
                        "title": card.title,
                        "details": card.details,
                        "column": card.column,
                        "archived": card.archived,
                    });
                    if let Some(time) = card.reminder {
                        row["reminder"] = json!(time);
                    }
                    row
                })
                .collect();
            json!({
                "id": board.id,
                "name": board.name,
                "color_index": board.color_index,
                "revision": board.revision,
                "cards": cards,
            })
        })
        .collect();
    json!({
        "project": project.id,
        "name": project.name,
        "max_boards": MAX_BOARDS,
        "color_count": BOARD_COLOR_COUNT,
        "boards": boards,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Timestamp;
    use crate::projects::ProjectBook;
    use crate::remote_control::phone_fixtures::is_the_example;
    use crate::remote_control::{DataQuery, RemoteOperation, RemoteRequest};

    fn request(sequence: u32, query: DataQuery) -> RemoteRequest {
        RemoteRequest {
            version: 1,
            operation: RemoteOperation::Data {
                generation: crate::group::DeviceId([1; 32]),
                session: crate::group::DeviceId([3; 32]),
                sequence,
                query,
            },
        }
    }

    #[test]
    fn phone_board_fixtures_match_contract() {
        let cases = [
            (
                "project-boards-request.json",
                request(
                    20,
                    DataQuery::ProjectBoards {
                        project: "kitchen".into(),
                    },
                ),
            ),
            (
                "project-board-create-request.json",
                request(
                    21,
                    DataQuery::ProjectBoardMutate {
                        project: "kitchen".into(),
                        action: PhoneBoardAction::CreateBoard {
                            board_id: "design".into(),
                            name: "Design".into(),
                            color_index: 1,
                        },
                    },
                ),
            ),
            (
                "project-board-rename-request.json",
                request(
                    22,
                    DataQuery::ProjectBoardMutate {
                        project: "kitchen".into(),
                        action: PhoneBoardAction::RenameBoard {
                            board_id: "design".into(),
                            name: "Visual Design".into(),
                            color_index: 2,
                        },
                    },
                ),
            ),
            (
                "project-board-delete-request.json",
                request(
                    23,
                    DataQuery::ProjectBoardMutate {
                        project: "kitchen".into(),
                        action: PhoneBoardAction::DeleteBoard {
                            board_id: "design".into(),
                        },
                    },
                ),
            ),
            (
                "project-board-add-card-request.json",
                request(
                    24,
                    DataQuery::ProjectBoardMutate {
                        project: "kitchen".into(),
                        action: PhoneBoardAction::AddCard {
                            board_id: "design".into(),
                            revision: 0,
                            title: "Review layout".into(),
                            details: "Check island spacing".into(),
                            column: BoardColumn::ToDo,
                            reminder: Some(
                                LocalTime::try_from("2030-05-14T09:00".to_owned()).unwrap(),
                            ),
                        },
                    },
                ),
            ),
            (
                "project-board-edit-card-request.json",
                request(
                    25,
                    DataQuery::ProjectBoardMutate {
                        project: "kitchen".into(),
                        action: PhoneBoardAction::EditCard {
                            board_id: "design".into(),
                            revision: 1,
                            card_id: 2,
                            title: "Review final layout".into(),
                            details: "Confirm island spacing with Alex".into(),
                            reminder: None,
                        },
                    },
                ),
            ),
            (
                "project-board-move-card-request.json",
                request(
                    26,
                    DataQuery::ProjectBoardMutate {
                        project: "kitchen".into(),
                        action: PhoneBoardAction::MoveCard {
                            board_id: "design".into(),
                            revision: 2,
                            card_id: 2,
                            column: BoardColumn::InProgress,
                        },
                    },
                ),
            ),
            (
                "project-board-move-to-board-request.json",
                request(
                    27,
                    DataQuery::ProjectBoardMutate {
                        project: "kitchen".into(),
                        action: PhoneBoardAction::MoveCardToBoard {
                            from_board: "main".into(),
                            revision: 1,
                            card_id: 1,
                            to_board: "design".into(),
                            column: BoardColumn::InProgress,
                        },
                    },
                ),
            ),
            (
                "project-board-archive-card-request.json",
                request(
                    28,
                    DataQuery::ProjectBoardMutate {
                        project: "kitchen".into(),
                        action: PhoneBoardAction::ArchiveCard {
                            board_id: "design".into(),
                            revision: 3,
                            card_id: 2,
                            archived: true,
                        },
                    },
                ),
            ),
            (
                "save-meeting-board-request.json",
                request(
                    29,
                    DataQuery::SaveMeeting {
                        project: "kitchen".into(),
                        id: "visit-1".into(),
                        revision: 0,
                        title: "Site visit".into(),
                        notes: "Measurements agreed.\nAction: Call Malik".into(),
                        add_actions: true,
                        board_id: Some("design".into()),
                    },
                ),
            ),
        ];

        for (file, req) in cases {
            if let RemoteOperation::Data { ref query, .. } = req.operation {
                query.validate().unwrap();
            }
            let value = serde_json::to_value(&req).unwrap();
            is_the_example(file, &value);
            let roundtrip: RemoteRequest = serde_json::from_value(value).unwrap();
            assert_eq!(roundtrip, req, "{file} roundtrip mismatch");
        }

        let now = Timestamp(1_800_000_000_000);
        let mut book = ProjectBook::default();
        book.create("kitchen", "Kitchen", now).unwrap();
        book.create_board("kitchen", "design", "Design", 1, now)
            .unwrap();
        book.change_board(
            "kitchen",
            0,
            BoardAction::Add {
                title: "Call Malik".into(),
                details: "Confirm tile quote".into(),
                column: BoardColumn::ToDo,
            },
            now,
        )
        .unwrap();
        let p = book
            .change_board_in(
                "kitchen",
                Some("design"),
                0,
                BoardAction::SetTask {
                    id: None,
                    title: "Review layout".into(),
                    details: "Check island spacing".into(),
                    column: BoardColumn::InProgress,
                    reminder: Some(LocalTime::try_from("2030-05-14T09:00".to_owned()).unwrap()),
                },
                now,
            )
            .unwrap();
        is_the_example("project-boards-response.json", &project_boards(&p));
    }

    #[test]
    fn phone_board_validation_rejects_bad_inputs() {
        let invalid = [
            PhoneBoardAction::CreateBoard {
                board_id: "../bad".into(),
                name: "Design".into(),
                color_index: 0,
            },
            PhoneBoardAction::CreateBoard {
                board_id: "design".into(),
                name: "   ".into(),
                color_index: 0,
            },
            PhoneBoardAction::CreateBoard {
                board_id: "design".into(),
                name: "Design".into(),
                color_index: BOARD_COLOR_COUNT,
            },
            PhoneBoardAction::MoveCard {
                board_id: "design".into(),
                revision: 0,
                card_id: 0,
                column: BoardColumn::Done,
            },
            PhoneBoardAction::AddCard {
                board_id: "design".into(),
                revision: 0,
                title: "Bad\ntitle".into(),
                details: String::new(),
                column: BoardColumn::ToDo,
                reminder: None,
            },
            PhoneBoardAction::MoveCardToBoard {
                from_board: "main".into(),
                revision: 0,
                card_id: 1,
                to_board: "bad id!".into(),
                column: BoardColumn::ToDo,
            },
        ];
        for action in invalid {
            assert!(action.validate().is_err(), "{action:?} should fail");
        }
    }
}
