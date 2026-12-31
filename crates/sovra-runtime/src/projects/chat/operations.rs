//! Project management is available to the user without exposing these edits
//! through the tool interface. Every command is bound to the current chat.
use super::{Session, literal};
use sovra_core::projects::{
    BoardCard, BoardColumn, OperationRequest, Project, ProjectBoard, ProjectEdit, ProjectError,
};

fn describe(card: &BoardCard, details: bool) -> String {
    let status = if card.archived {
        "Archived"
    } else {
        card.column.label()
    };
    let mut line = format!("#{} {} · {status}", card.id, literal(&card.title));
    if let Some(time) = card
        .reminder
        .filter(|_| !card.archived && card.column != BoardColumn::Done)
    {
        line.push_str(" · Reminder ");
        line.push_str(&String::from(time).replace('T', " "));
    }
    if details && !card.details.is_empty() {
        line.push_str("\n\n");
        line.push_str(&literal(&card.details));
    }
    line
}

fn card_text(project: &Project, id: u64) -> Result<String, String> {
    project
        .find_card(id)
        .map(|(board, card)| {
            let mut text = describe(card, true);
            if project.board_count() > 1 {
                text = format!("{} · {text}", literal(&board.name));
            }
            text
        })
        .ok_or_else(|| {
            "I couldn’t find that task. Try “Show boards” or “List archived tasks”.".into()
        })
}

/// The tasks of a board, what is to be done first.
fn board_lines(board: &ProjectBoard) -> String {
    let mut cards: Vec<_> = board.cards.iter().filter(|c| !c.archived).collect();
    if cards.is_empty() {
        return format!(
            "No tasks yet. Try “Add task to {}: Compare quotes”.",
            literal(&board.name)
        );
    }
    cards.sort_by_key(|card| {
        BoardColumn::ALL
            .into_iter()
            .position(|column| column == card.column)
    });
    cards
        .into_iter()
        .map(|card| format!("- {}", describe(card, false)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every board that has tasks, with them. The others are only named, and only
/// counted when they are many.
pub(super) fn boards(project: &Project) -> String {
    const NAMED: usize = 4;
    let used = |board: &&ProjectBoard| board.cards.iter().any(|card| !card.archived);
    let empty: Vec<_> = project.boards().filter(|board| !used(board)).collect();
    if project.board_count() == 1 || empty.len() == project.board_count() {
        let board = project
            .boards()
            .next()
            .map(|board| format!("\n**{}**\n\n{}", literal(&board.name), board_lines(board)))
            .unwrap_or_default();
        return match project.board_count() {
            0 | 1 => board,
            count => format!("{board}\n\nThis project has {count} boards, all without tasks."),
        };
    }
    let mut parts: Vec<_> = project
        .boards()
        .filter(used)
        .map(|board| {
            format!(
                "\n**{}** · {}\n\n{}",
                literal(&board.name),
                board.left_in_words(),
                board_lines(board)
            )
        })
        .collect();
    if empty.len() > NAMED {
        parts.push(format!(
            "\n{} more boards have no tasks yet. Type “Show boards” to see them all.",
            empty.len()
        ));
    } else if !empty.is_empty() {
        let names: Vec<_> = empty.iter().map(|board| literal(&board.name)).collect();
        parts.push(format!("\nNo tasks yet on {}.", names.join(", ")));
    }
    parts.join("\n")
}

fn status(project: &Project) -> String {
    let about = if project.about.is_empty() {
        "Try “Set project description: Plan the move” to give this project's chats some background."
            .to_owned()
    } else {
        literal(&project.about)
    };
    let lanes = BoardColumn::ALL
        .map(|column| {
            let count = project
                .all_cards()
                .filter(|(_, c)| !c.archived && c.column == column)
                .count();
            format!("{} {count}", column.label())
        })
        .join(" · ");
    let board_label = if project.board_count() == 1 {
        "**Board**".to_owned()
    } else {
        format!("**Boards ({})**", project.board_count())
    };
    let files = match (project.in_use(), project.sources.len()) {
        (used, all) if used == all => all.to_string(),
        (used, all) => format!("{all} ({used} switched on)"),
    };
    format!(
        "{about}\n\n{board_label} · {lanes}\n\n**Chats** {} · **Files and notes** {files} · **Meetings** {} · **Coding projects** {}",
        project.chats.len(),
        project.meetings.len(),
        project.code_projects.len()
    )
}

fn list(items: impl Iterator<Item = String>, empty: &str) -> String {
    let lines = items.map(|item| format!("- {item}")).collect::<Vec<_>>();
    if lines.is_empty() {
        empty.into()
    } else {
        lines.join("\n")
    }
}

/// What was done, with the names as the project has them and not as they were typed.
fn edit_result(before: &Project, project: &Project, edit: &ProjectEdit) -> Result<String, String> {
    let name = literal(&project.name);
    let called = |board: &str| {
        before
            .named_board(board)
            .map_or_else(|_| literal(board), |board| literal(&board.name))
    };
    match edit {
        ProjectEdit::Rename(_) => Ok(format!("The project is now called {name}.")),
        ProjectEdit::Description(_) => Ok(format!(
            "Updated the description for {name}.\n\n{}",
            literal(&project.about)
        )),
        ProjectEdit::CreateBoard(board) => Ok(format!(
            "Created the board **{}** in {name}.",
            literal(board)
        )),
        ProjectEdit::RenameBoard { board, name: new } => Ok(format!(
            "The board {} is now called **{}**.",
            called(board),
            literal(new)
        )),
        ProjectEdit::DeleteBoard { board, .. } => {
            Ok(format!("Deleted the board {} from {name}.", called(board)))
        }
        ProjectEdit::MoveToBoard { id, board } => Ok(format!(
            "Moved task #{id} to **{}** in {name}.\n\n{}",
            called(board),
            card_text(project, *id)?
        )),
        ProjectEdit::Source { name: source, on } => {
            let state = if *on { "on" } else { "off" };
            Ok(format!(
                "{} is switched {state} in {name}.",
                literal(source)
            ))
        }
        ProjectEdit::Archive(id) => Ok(format!(
            "Archived task #{id} in {name}. Type “Restore task {id}” to bring it back."
        )),
        ProjectEdit::Reminder(id, None) => {
            Ok(format!("Cleared the reminder for task #{id} in {name}."))
        }
        ProjectEdit::Title(id, _)
        | ProjectEdit::Details(id, _)
        | ProjectEdit::Move(id, _)
        | ProjectEdit::Reminder(id, Some(_))
        | ProjectEdit::Restore(id) => card_text(project, *id),
    }
}

impl Session {
    pub(super) async fn edit_project(
        &self,
        project: &Project,
        edit: &ProjectEdit,
    ) -> Result<String, String> {
        let now = crate::now();
        let zone = crate::user_zone();
        let _order = self.shared.telling.lock().await;
        let changes = self.shared.apply(|book| {
            self.project(book).map_err(ProjectError)?;
            Ok(vec![edit.apply(book, project, now, &zone)?])
        })?;
        // A repeated edit may have left everything as it was.
        let answer = edit_result(project, changes.first().unwrap_or(project), edit);
        self.shared
            .report_change(Some(&project.id), Ok(changes))
            .await;
        answer
    }

    pub(super) async fn operation_reply(
        &self,
        project: &Project,
        request: OperationRequest,
    ) -> Result<String, String> {
        let body = match request {
            OperationRequest::Edit(edit) => {
                if let Some(question) = edit.asks_first(project).map_err(|e| e.0)? {
                    return Ok(question);
                }
                return self.edit_project(project, &edit).await;
            }
            OperationRequest::Status => status(project),
            OperationRequest::Card(id) => card_text(project, id)?,
            OperationRequest::Boards => list(
                project
                    .boards()
                    .map(|b| format!("**{}** · {}", literal(&b.name), b.left_in_words())),
                "No boards yet.",
            ),
            OperationRequest::Board(board_name) => {
                let board = project.named_board(&board_name).map_err(|e| e.0)?;
                format!(
                    "**{}** · {}\n\n{}",
                    literal(&board.name),
                    board.left_in_words(),
                    board_lines(board)
                )
            }
            OperationRequest::AddToBoard {
                board: board_name,
                task,
                is_todo,
            } => {
                let now = crate::now();
                let zone = crate::user_zone();
                let (title, reminder) = if is_todo {
                    let (t, r) = sovra_core::projects::task_with_reminder(&task, now, &zone)
                        .map_err(|e| e.0)?;
                    (t.to_owned(), r)
                } else {
                    (task, None)
                };
                let target = project.named_board(&board_name).map_err(|e| e.0)?;
                let target_id = target.id.clone();
                let target_name = target.name.clone();
                let target_rev = target.revision;
                let action = sovra_core::projects::BoardAction::SetTask {
                    id: None,
                    title,
                    details: String::new(),
                    column: BoardColumn::ToDo,
                    reminder,
                };
                let _order = self.shared.telling.lock().await;
                let mut added_card = None;
                let changes = self.shared.apply(|book| {
                    let p = self.project(book).map_err(ProjectError)?;
                    let next_id = p.next_card_id()?;
                    let b = p
                        .board_by_id(&target_id)
                        .ok_or_else(|| ProjectError("That board is no longer here.".into()))?;
                    let card = b.preview_with_next_id(&action, next_id)?;
                    let updated = book.change_board_in(
                        &project.id,
                        Some(&target_id),
                        target_rev,
                        action,
                        now,
                    )?;
                    added_card = Some(card);
                    Ok(vec![updated])
                })?;
                self.shared
                    .report_change(Some(&project.id), Ok(changes))
                    .await;
                let card = added_card.ok_or_else(|| "Couldn’t add that task.".to_owned())?;
                let when = reminder.map_or_else(String::new, |t| {
                    format!(
                        " I’ll remind you on {} ({}).",
                        String::from(t).replace('T', " "),
                        zone.label(now)
                    )
                });
                // The project was checked while the task was saved, and is a newer one now.
                return Ok(format!(
                    "Added #{} {} to **To do** on **{}**.{when}",
                    card.id,
                    literal(&card.title),
                    literal(&target_name)
                ));
            }
            OperationRequest::Archived => list(
                project
                    .all_cards()
                    .filter(|(_, c)| c.archived)
                    .map(|(b, c)| {
                        let line = describe(c, false);
                        if project.board_count() > 1 {
                            format!("{} · {line}", literal(&b.name))
                        } else {
                            line
                        }
                    }),
                "No archived tasks here.",
            ),
            OperationRequest::Reminders => {
                let mut cards = project
                    .all_cards()
                    .filter(|(_, c)| {
                        !c.archived && c.column != BoardColumn::Done && c.reminder.is_some()
                    })
                    .collect::<Vec<_>>();
                cards.sort_by_key(|(_, card)| card.reminder);
                list(
                    cards.into_iter().map(|(b, c)| {
                        let line = describe(c, false);
                        if project.board_count() > 1 {
                            format!("{} · {line}", literal(&b.name))
                        } else {
                            line
                        }
                    }),
                    "No reminders on open tasks. Try “Set reminder for task 1 tomorrow at 9am”.",
                )
            }
            OperationRequest::Coding => list(
                project.coding_names().iter().map(|name| literal(name)),
                "No coding projects linked. Use Add → Coding project to choose one.",
            ),
            OperationRequest::Sources => list(
                project.sources.iter().map(|s| {
                    let state = if s.on { "On" } else { "Off" };
                    format!("{} {} · {state}", s.kind_label(), literal(&s.label()))
                }),
                "No sources yet. Add a file, folder or note.",
            ),
            OperationRequest::Refresh(name) => {
                let source = project.named_source(&name).map_err(|error| error.0)?;
                self.checked(project, ()).await?;
                self.shared
                    .refresh_source(&project.id, &source.path)
                    .await?;
                format!(
                    "Requested a refresh of {}. Type “Show files” to check progress.",
                    literal(&source.label())
                )
            }
        };
        self.checked(
            project,
            format!("**Project** {}\n\n{body}", literal(&project.name)),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use sovra_core::{
        Command, ConversationContext, Event,
        projects::{ProjectCommand, ProjectEvent},
    };
    use std::time::Duration;

    #[tokio::test]
    async fn project_chat_edits_and_reads_the_active_project_without_a_model() {
        let client = crate::start("test").unwrap();
        let events = client.events();
        client
            .send(Command::Projects(ProjectCommand::Create {
                id: "kitchen".into(),
                name: "Kitchen".into(),
                chat: Some("chat".into()),
            }))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut project = loop {
                if let Event::Projects(ProjectEvent::Changed(p)) = events.recv().await.unwrap() {
                    break p;
                }
            };
            let mut stale = project.clone();
            stale.id = "another".into();
            for (prompt, expected_context, expected_error) in [
                ("Rename project to Other", &stale, "project"),
                ("Archive card 999", &project, "board"),
                ("Turn on source Outside", &project, "Show sources"),
            ] {
                client
                    .send(Command::RunPrompt {
                        session_id: "chat".into(),
                        prompt: prompt.into(),
                        context: Some(
                            ConversationContext::default().in_project(Some(expected_context)),
                        ),
                    })
                    .unwrap();
                loop {
                    match events.recv().await.unwrap() {
                        Event::AgentError { message, .. } => {
                            assert!(message.contains(expected_error), "{prompt}: {message}");
                            break;
                        }
                        Event::Projects(ProjectEvent::Changed(_))
                        | Event::AgentCompleted { .. } => {
                            panic!("Unexpected edit or success for {prompt}")
                        }
                        _ => {}
                    }
                }
            }
            for (prompt, expected) in [
                ("Show project status", "Kitchen"),
                ("Rename project to Kitchen work", "Kitchen work"),
                ("Set project description: Keep receipts", "Keep receipts"),
                ("Show project status", "Keep receipts"),
                ("Add todo to order taps", "order taps"),
                ("Rename card 1 to Order tiles", "Order tiles"),
                ("Set details for card 1: Check width", "Check width"),
                ("Set reminder for card 1 tomorrow at 10am", "10:00"),
                ("List reminders", "Order tiles"),
                ("Archive card 1", "Restore task 1"),
                ("List reminders", "No reminders"),
                ("Show archived cards", "Order tiles"),
                ("Restore card 1", "To do"),
                ("Complete task 1", "Done"),
                ("Show card 1", "Check width"),
                ("Create board: Design", "Design"),
                ("Create board: Launch", "Launch"),
                (
                    "Add todo to Design: Review layout",
                    "Added #2 Review layout",
                ),
                ("Add todo to Launch: Send invites", "Added #3 Send invites"),
                ("Show board Design", "Review layout"),
                ("Show board", "**Design** · 1 task left"),
                ("Create a board called Ideas", "**Ideas**"),
                ("Show boards", "**Ideas** · No tasks yet"),
                ("Rename board Ideas to Later", "**Later**"),
                ("Move task 2 to board Later", "**Later**"),
                ("Delete board Later", "Delete board Later and its tasks"),
                ("Move task 2 to board Design", "**Design**"),
                ("Delete the later board", "Deleted the board Later"),
                ("Add a task: Call Sam", "Added #4 Call Sam to **To do**"),
                ("Move task 4 to board Design", "**Design**"),
                ("Show sources", "No sources"),
                ("List coding projects", "No coding"),
            ] {
                client
                    .send(Command::RunPrompt {
                        session_id: "chat".into(),
                        prompt: prompt.into(),
                        context: Some(ConversationContext::default().in_project(Some(&project))),
                    })
                    .unwrap();
                let mut answer = String::new();
                loop {
                    match events.recv().await.unwrap() {
                        Event::Projects(ProjectEvent::Changed(p)) => project = p,
                        Event::AgentChunk { text, .. } => answer.push_str(&text),
                        Event::AgentCompleted { .. } => break,
                        Event::AgentError { message, .. } => panic!("{prompt} failed: {message}"),
                        _ => {}
                    }
                }
                assert!(answer.contains(expected), "{prompt}: {answer:?}");
            }
            assert_eq!(project.board.cards.len(), 1);
            assert_eq!(project.all_cards().count(), 4, "each was added once");
            assert_eq!(project.name, "Kitchen work");
            assert_eq!(project.board.cards[0].title, "Order tiles");
        })
        .await
        .unwrap();
        client.send(Command::Shutdown).unwrap();
        client.stopped().await;
    }
}
