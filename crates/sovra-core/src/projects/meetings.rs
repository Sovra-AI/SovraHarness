//! One project revision stores both the notes and any cards they create.
use super::{
    BoardAction, BoardColumn, Project, ProjectBook, ProjectError, refuse, task_with_reminder,
    valid_id,
};
use crate::{LocalZone, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MAX_MEETINGS: usize = 200;
pub const MAX_MEETING_NOTES: usize = 32_000;
pub const MAX_MEETING_TITLE: usize = 120;
pub const STALE_MEETING: &str = "This meeting changed on another device. Keep your notes and open the latest version before saving again.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingAction {
    /// The original line remains stable even when a card is renamed or archived.
    pub title: String,
    pub card_id: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectMeeting {
    pub id: String,
    pub title: String,
    pub revision: u64,
    pub notes: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub actions: Vec<MeetingAction>,
    #[serde(default)]
    added_actions: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingDraft {
    pub id: String,
    pub revision: u64,
    pub title: String,
    pub notes: String,
    pub add_actions: bool,
    pub board_id: Option<String>,
}

fn action_text(line: &str) -> Option<&str> {
    let line = line.trim();
    let line = ["- ", "* ", "• "]
        .iter()
        .find_map(|s| line.strip_prefix(s))
        .unwrap_or(line)
        .trim();
    let lower = line.to_ascii_lowercase();
    if lower.starts_with("[x]") {
        return None;
    }
    for prefix in [
        "[ ] ",
        "action:",
        "action item:",
        "todo:",
        "to do:",
        "task:",
        "follow up:",
        "follow-up:",
    ] {
        if lower.starts_with(prefix) {
            return Some(line[prefix.len()..].trim()).filter(|s| !s.is_empty());
        }
    }
    let (owner, what) = lower.split_once(" will ")?;
    let verb = what.split_whitespace().next()?;
    ((1..=3).contains(&owner.split_whitespace().count())
        && !line.ends_with('?')
        && !matches!(verb, "not" | "never"))
    .then_some(line)
}

pub fn meeting_actions(notes: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    notes
        .lines()
        .filter_map(action_text)
        .filter(|s| seen.insert(s.to_lowercase()))
        .map(str::to_owned)
        .collect()
}
impl Project {
    pub fn meeting(&self, id: &str) -> Option<&ProjectMeeting> {
        self.meetings.iter().find(|m| m.id == id)
    }
    pub fn pending_meeting_actions(&self, id: &str, notes: &str) -> Vec<String> {
        let linked: BTreeSet<_> = self
            .meeting(id)
            .into_iter()
            .flat_map(|m| m.actions.iter().map(|a| a.title.to_lowercase()))
            .collect();
        meeting_actions(notes)
            .into_iter()
            .filter(|a| !linked.contains(&a.to_lowercase()))
            .collect()
    }
}
impl ProjectBook {
    pub fn save_meeting(
        &mut self,
        id: &str,
        draft: MeetingDraft,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.save_meeting_in_zone(id, draft, now, &LocalZone::utc())
    }
    pub fn save_meeting_in_zone(
        &mut self,
        id: &str,
        draft: MeetingDraft,
        now: Timestamp,
        zone: &LocalZone,
    ) -> Result<Project, ProjectError> {
        let title = draft.title.trim();
        if !valid_id(&draft.id)
            || title.is_empty()
            || title.chars().count() > MAX_MEETING_TITLE
            || title.chars().any(char::is_control)
        {
            return refuse("Use a one-line meeting title of up to 120 characters.");
        }
        if draft.notes.len() > MAX_MEETING_NOTES {
            return refuse("These notes are too long. Save part in a second meeting.");
        }
        self.change(id, now, |project| {
            let old = project.meeting(&draft.id);
            // A line whose task went with its board can become a task again.
            let to_add = draft.add_actions
                && old.is_some_and(|m| m.revision == draft.revision)
                && !project
                    .pending_meeting_actions(&draft.id, &draft.notes)
                    .is_empty();
            if !to_add
                && let Some(m) = old
                && (m.revision == draft.revision
                    || draft.revision.checked_add(1) == Some(m.revision))
                && m.title == title
                && m.notes == draft.notes
                && m.added_actions == draft.add_actions
            {
                return Ok(());
            }
            if old.map_or(0, |m| m.revision) != draft.revision {
                return refuse(STALE_MEETING);
            }
            if old.is_none() && project.meetings.len() >= MAX_MEETINGS {
                return refuse("This project already has 200 meetings.");
            }
            let mut meeting = ProjectMeeting {
                id: draft.id.clone(),
                title: title.into(),
                notes: draft.notes,
                revision: draft
                    .revision
                    .checked_add(1)
                    .ok_or_else(|| ProjectError(STALE_MEETING.into()))?,
                created_at: old.map_or(now, |m| m.created_at),
                updated_at: old.map_or(now, |m| now.max(m.updated_at)),
                actions: old.map(|m| m.actions.clone()).unwrap_or_default(),
                added_actions: draft.add_actions,
            };
            if draft.add_actions {
                let new = project.pending_meeting_actions(&meeting.id, &meeting.notes);
                if !new.is_empty() {
                    let mut next_id = project.next_card_id()?;
                    let target_board = draft.board_id.as_deref();
                    let board = match target_board {
                        None => &mut project.board,
                        Some(bid) => project
                            .board_by_id_mut(bid)
                            .ok_or_else(|| ProjectError("That board is no longer here.".into()))?,
                    };
                    for original in new {
                        let (task, reminder) = task_with_reminder(&original, now, zone)?;
                        let mut task = task.split_whitespace().collect::<Vec<_>>().join(" ");
                        if task.chars().count() > 120 {
                            task = task.chars().take(119).chain(['…']).collect();
                        }
                        let card = board.preview_with_next_id(
                            &BoardAction::SetTask {
                                id: None,
                                title: task,
                                details: format!("Meeting: {title}"),
                                column: BoardColumn::ToDo,
                                reminder,
                            },
                            next_id,
                        )?;
                        next_id = next_id.checked_add(1).ok_or_else(|| {
                            ProjectError("This project has no more task numbers.".into())
                        })?;
                        meeting.actions.push(MeetingAction {
                            title: original,
                            card_id: card.id,
                        });
                        board.cards.push(card);
                    }
                    board.revision = board
                        .revision
                        .checked_add(1)
                        .ok_or_else(|| ProjectError("The board could not be updated.".into()))?;
                }
            }
            project.meetings.retain(|m| m.id != meeting.id);
            project.meetings.insert(0, meeting);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote_control::{DataQuery, RemoteOperation, RemoteRequest, data};
    fn draft(notes: &str) -> MeetingDraft {
        MeetingDraft {
            id: "visit-1".into(),
            revision: 0,
            title: "Site visit".into(),
            notes: notes.into(),
            add_actions: true,
            board_id: None,
        }
    }
    const NOW: Timestamp = Timestamp(1_800_000_000_000);
    #[test]
    fn meetings_keep_one_card_per_action_and_dont_undo_board_changes() {
        let mut book = ProjectBook::default();
        let old = book.create("kitchen", "Kitchen", NOW).unwrap();
        assert_eq!(
            Project::from_row(&old.row().unwrap().record_json).unwrap(),
            old
        );
        let d = draft(
            "Planning\n- [ ] Call Malik\nAction: call malik\nAlex will send quotes\nMary will not attend\n- [x] Call Pat\nWill Alex reply?\nTodo: Review tomorrow at 9am",
        );
        let saved = book.save_meeting("kitchen", d.clone(), NOW).unwrap();
        assert_eq!(saved.board.cards.len(), 3);
        assert_eq!(saved.board.revision, 1);
        assert!(saved.board.cards[2].reminder.is_some());
        assert_eq!(
            book.save_meeting("kitchen", d.clone(), Timestamp(NOW.0 + 100))
                .unwrap(),
            saved
        );
        book.change_board(
            "kitchen",
            1,
            BoardAction::Move {
                id: 1,
                column: BoardColumn::Done,
            },
            NOW,
        )
        .unwrap();
        let mut edited = d.clone();
        edited.revision = 1;
        edited.notes.push_str("\nAction: Print agenda");
        let updated = book.save_meeting("kitchen", edited, NOW).unwrap();
        assert_eq!(updated.board.cards.len(), 4);
        assert_eq!(updated.board.cards[0].column, BoardColumn::Done);
        assert_eq!(
            book.save_meeting("kitchen", d, NOW).unwrap_err().0,
            STALE_MEETING
        );
        assert_eq!(book.get("kitchen"), Some(&updated));
        assert_eq!(
            Project::from_row(&updated.row().unwrap().record_json).unwrap(),
            updated
        );
    }
    /// Regression: the next task got the number of the deleted one, and the meeting
    /// said that it was its own.
    #[test]
    fn a_meeting_forgets_the_tasks_that_went_with_their_board() {
        let mut book = ProjectBook::default();
        book.create("kitchen", "Kitchen", NOW).unwrap();
        book.create_board("kitchen", "design", "Design", 1, NOW)
            .unwrap();
        let mut d = draft("Action: Rent chairs");
        d.board_id = Some("design".into());
        let saved = book.save_meeting("kitchen", d, NOW).unwrap();
        assert_eq!(saved.meetings[0].actions[0].card_id, 1);
        let left = book.delete_board("kitchen", "design", NOW).unwrap();
        assert_eq!(left.meetings[0].actions, []);
        assert_eq!(
            left.pending_meeting_actions("visit-1", "Action: Rent chairs"),
            ["Rent chairs"],
            "the line can become a task again"
        );
        let other = BoardAction::Add {
            title: "Something else".into(),
            details: String::new(),
            column: BoardColumn::ToDo,
        };
        let project = book.change_board("kitchen", 0, other, NOW).unwrap();
        assert_eq!(project.board.cards[0].id, 2, "#1 was the deleted one");
        assert_eq!(project.meetings[0].actions, []);

        // Saving it again as it is makes the task, and once more changes nothing.
        let mut again = draft("Action: Rent chairs");
        again.revision = 1;
        let made = book.save_meeting("kitchen", again.clone(), NOW).unwrap();
        assert_eq!(made.board.cards[1].title, "Rent chairs");
        assert_eq!(made.meetings[0].actions[0].card_id, 3);
        assert_eq!(book.save_meeting("kitchen", again, NOW).unwrap(), made);
    }
    #[test]
    fn meetings_preserve_notes_on_opt_out_and_roll_back_all_cards_on_failure() {
        let mut book = ProjectBook::default();
        book.create("kitchen", "Kitchen", NOW).unwrap();
        let mut d = draft("Action: first\nTodo: second at 25:00");
        assert!(book.save_meeting("kitchen", d.clone(), NOW).is_err());
        assert_eq!(book.get("kitchen").unwrap().board.cards.len(), 0);
        d.add_actions = false;
        let saved = book.save_meeting("kitchen", d.clone(), NOW).unwrap();
        assert_eq!(saved.meetings[0].notes, d.notes);
        assert_eq!(saved.board.cards.len(), 0);
        d.revision = 1;
        d.add_actions = true;
        d.notes = "Action: first".into();
        let updated = book.save_meeting("kitchen", d, NOW).unwrap();
        assert_eq!(updated.board.cards.len(), 1);
    }
    #[test]
    fn phone_meeting_fixtures_have_the_same_notes_and_card_and_lists_omit_private_text() {
        let mut book = ProjectBook::default();
        book.create("kitchen", "Kitchen", NOW).unwrap();
        let req: RemoteRequest = serde_json::from_str(include_str!(
            "../remote_control/fixtures/save-meeting-request.json"
        ))
        .unwrap();
        let RemoteOperation::Data { query, .. } = req.operation else {
            panic!()
        };
        query.validate().unwrap();
        let DataQuery::SaveMeeting {
            project,
            id,
            revision,
            title,
            notes,
            add_actions,
            board_id,
        } = query
        else {
            panic!()
        };
        let saved = book
            .save_meeting(
                &project,
                MeetingDraft {
                    id: id.clone(),
                    revision,
                    title,
                    notes,
                    add_actions,
                    board_id,
                },
                NOW,
            )
            .unwrap();
        assert_eq!(
            data::meeting(&saved, &id, 1).unwrap(),
            serde_json::from_str::<serde_json::Value>(include_str!(
                "../remote_control/fixtures/meeting-response.json"
            ))
            .unwrap()
        );
        assert!(!data::meetings(&saved).to_string().contains("Malik"));
        assert_eq!(
            data::meeting_projects(&book)["projects"][0]["meeting_count"],
            1
        );
        assert!(
            DataQuery::Meeting {
                project: "../".into(),
                id
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn meeting_actions_can_target_an_extra_board_with_unique_card_ids() {
        let mut book = ProjectBook::default();
        book.create("kitchen", "Kitchen", NOW).unwrap();
        book.create_board("kitchen", "design", "Design", 1, NOW)
            .unwrap();
        book.change_board(
            "kitchen",
            0,
            BoardAction::Add {
                title: "Existing".into(),
                details: String::new(),
                column: BoardColumn::ToDo,
            },
            NOW,
        )
        .unwrap();
        let mut d = draft("Action: Review swatches");
        d.board_id = Some("design".into());
        let saved = book.save_meeting("kitchen", d, NOW).unwrap();
        assert_eq!(saved.board.cards.len(), 1);
        let design = saved.board_by_id("design").unwrap();
        assert_eq!(design.cards.len(), 1);
        assert_eq!(design.cards[0].id, 2);
        assert_eq!(design.cards[0].title, "Review swatches");
        assert_eq!(saved.meetings[0].actions[0].card_id, 2);
    }
}
