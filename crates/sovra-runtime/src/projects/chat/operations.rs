//! Project management is available to the user without exposing these edits
//! through the tool interface. Every command is bound to the current chat.
use super::{Session, literal};
use sovra_core::projects::{
    BoardCard, BoardColumn, OperationRequest, Project, ProjectEdit, ProjectError,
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
        .board
        .cards
        .iter()
        .find(|c| c.id == id)
        .map(|card| describe(card, true))
        .ok_or_else(|| {
            "I couldn’t find that card. Try “Show board” or “List archived cards”.".into()
        })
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
                .board
                .cards
                .iter()
                .filter(|c| !c.archived && c.column == column)
                .count();
            format!("{} {count}", column.label())
        })
        .join(" · ");
    format!(
        "{about}\n\n**Board** · {lanes}\n\n**Meetings** {} · **Chats** {} · **Sources on** {}/{} · **Coding projects** {}",
        project.meetings.len(),
        project.chats.len(),
        project.in_use(),
        project.sources.len(),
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

fn edit_result(project: &Project, edit: &ProjectEdit) -> Result<String, String> {
    let name = literal(&project.name);
    match edit {
        ProjectEdit::Rename(_) => Ok(format!("The project is now called {name}.")),
        ProjectEdit::Description(_) => Ok(format!(
            "Updated the description for {name}.\n\n{}",
            literal(&project.about)
        )),
        ProjectEdit::Source { name: source, on } => {
            let state = if *on { "on" } else { "off" };
            Ok(format!(
                "{} is switched {state} in {name}.",
                literal(source)
            ))
        }
        ProjectEdit::Archive(id) => Ok(format!(
            "Archived card #{id} in {name}. Type “Restore card {id}” to bring it back."
        )),
        ProjectEdit::Reminder(id, None) => {
            Ok(format!("Cleared the reminder for card #{id} in {name}."))
        }
        ProjectEdit::Title(id, _)
        | ProjectEdit::Details(id, _)
        | ProjectEdit::Move(id, _)
        | ProjectEdit::Reminder(id, Some(_))
        | ProjectEdit::Restore(id) => Ok(format!(
            "**Board** · {name}\n\n{}",
            card_text(project, *id)?
        )),
    }
}

impl Session {
    async fn edit_project(&self, project: &Project, edit: &ProjectEdit) -> Result<String, String> {
        let now = crate::now();
        let zone = crate::user_zone();
        let _order = self.shared.telling.lock().await;
        let changes = self.shared.apply(|book| {
            self.project(book).map_err(ProjectError)?;
            Ok(vec![edit.apply(book, project, now, &zone)?])
        })?;
        // A repeated edit may have left everything as it was.
        let answer = edit_result(changes.first().unwrap_or(project), edit);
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
            OperationRequest::Edit(edit) => return self.edit_project(project, &edit).await,
            OperationRequest::Status => status(project),
            OperationRequest::Card(id) => card_text(project, id)?,
            OperationRequest::Archived => list(
                project
                    .board
                    .cards
                    .iter()
                    .filter(|c| c.archived)
                    .map(|c| describe(c, false)),
                "No archived cards here.",
            ),
            OperationRequest::Reminders => {
                let mut cards = project
                    .board
                    .cards
                    .iter()
                    .filter(|c| {
                        !c.archived && c.column != BoardColumn::Done && c.reminder.is_some()
                    })
                    .collect::<Vec<_>>();
                cards.sort_by_key(|card| card.reminder);
                list(
                    cards.into_iter().map(|c| describe(c, false)),
                    "No reminders on open cards. Try “Set reminder for card 1 tomorrow at 9am”.",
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
                ("Archive card 1", "Restore card 1"),
                ("List reminders", "No reminders"),
                ("Show archived cards", "Order tiles"),
                ("Restore card 1", "To do"),
                ("Complete task 1", "Done"),
                ("Show card 1", "Check width"),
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
            assert_eq!(project.name, "Kitchen work");
            assert_eq!(project.board.cards[0].title, "Order tiles");
        })
        .await
        .unwrap();
        client.send(Command::Shutdown).unwrap();
        client.stopped().await;
    }
}
