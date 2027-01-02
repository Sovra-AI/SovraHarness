//! Brings what a group shares live into a project on this computer.
//!
//! What goes the other way is decided in [`sovra_core::projects::live`]. Chats, code,
//! files and everything else that is only this computer's stays as it is here. So does a
//! change that waits to be shared, and a text that came from other people in the group:
//! it was never shared on, so the words at this place are older ones.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;

use sovra_core::Timestamp;
use sovra_core::group::{LiveProjectCard, LiveProjectState};
use sovra_core::projects::live::{joined_meeting_id, one_line};
use sovra_core::projects::{
    BoardAction, JoinedProject, LiveItem, MAX_MEETING_NOTES, MAX_MEETING_TITLE, MAX_PROJECT_ABOUT,
    MAX_PROJECT_NAME, MeetingDraft, Project, ProjectBook, ProjectError, SharedPlace,
};

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn truncate_bytes(text: &str, max_bytes: usize) -> String {
    let mut end = text.len().min(max_bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// The note in a copy that holds what was shared.
pub(crate) struct CopyNote {
    pub(crate) home: PathBuf,
    pub(crate) path: PathBuf,
    pub(crate) written: String,
}

/// Renders a readable markdown snapshot of a [`LiveProjectState`] for `JoinedProject::note`
/// so existing project notes and search see all synced notes, board cards, meetings, and
/// attached file names.
pub(crate) fn live_project_summary_markdown(live: &LiveProjectState) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# {}", live.name);
    if !live.about.trim().is_empty() {
        let _ = writeln!(out, "\n{}", live.about.trim());
    }
    if !live.cards.is_empty() {
        let _ = writeln!(out, "\n## Board");
        for card in live.cards.values() {
            if card.archived {
                continue;
            }
            let _ = writeln!(out, "- [{}] {}", card.column.label(), card.title);
            if !card.details.trim().is_empty() {
                let _ = writeln!(out, "  {}", card.details.trim());
            }
        }
    }
    if !live.notes.is_empty() {
        let _ = writeln!(out, "\n## Notes");
        for note in live.notes.values() {
            let _ = writeln!(out, "\n### {}\n{}", note.title, note.markdown);
        }
    }
    if !live.meetings.is_empty() {
        let _ = writeln!(out, "\n## Meetings");
        for meeting in live.meetings.values() {
            let _ = writeln!(out, "\n### {}\n{}", meeting.title, meeting.notes);
        }
    }
    let active_files: Vec<_> = live.files.values().filter(|f| f.active).collect();
    if !active_files.is_empty() {
        let _ = writeln!(out, "\n## Shared files");
        for file in active_files {
            let _ = writeln!(
                out,
                "- {} ({} bytes)",
                file.manifest.file_name, file.manifest.total_bytes
            );
        }
    }
    out
}

/// Brings `live` into the project `local_id`, which is made when it is new, and writes
/// down where it came from, and whose words it brought. `found` is that place for a
/// project that does not have it yet. However much of it is new, it is one change of the
/// project.
pub(crate) fn apply_live_project_to_book(
    book: &mut ProjectBook,
    local_id: &str,
    live: &LiveProjectState,
    found: SharedPlace,
    note: Option<CopyNote>,
    now: Timestamp,
) -> Result<Project, ProjectError> {
    let before = book.get(local_id).cloned();
    let name = one_line(&live.name, "Shared project", MAX_PROJECT_NAME);
    if before.is_none() {
        book.create(local_id, &name, now)?;
    }
    let project = read(book, local_id)?;
    let mut place = project.place(&found).cloned().unwrap_or(found);
    // A change that still waits, for these people or others, is newer than what is here.
    let waiting: BTreeSet<LiveItem> = (project.shared_places.iter())
        .flat_map(|place| place.waiting.iter().cloned())
        .collect();
    let space = place.space;
    let stays = |item: &LiveItem| waiting.contains(item) || !project.may_read(item, &space);
    if !stays(&LiveItem::Name) {
        book.rename(local_id, &name, now)?;
    }
    if !stays(&LiveItem::About) {
        let about = truncate_chars(&live.about, MAX_PROJECT_ABOUT);
        book.set_about(local_id, &about, now)?;
    }

    let mut cards: Vec<_> = live.cards.values().collect();
    // By number, not by letter: task 10 comes after task 9.
    cards.sort_by_key(|card| (card.card_uid.len(), &card.card_uid));
    for card in cards {
        match place.item_of(&project, &card.card_uid) {
            Some(LiveItem::Task(id)) => bring_task(book, local_id, id, card, &stays, now)?,
            // It has the name of something else.
            Some(_) => {}
            None => {
                let id = read(book, local_id)?.next_card_id()?;
                let add = BoardAction::Add {
                    title: one_line(&card.title, "Card", 120),
                    details: truncate_chars(&card.details, 2_000),
                    column: card.column,
                };
                // A full board takes no more; the rest still comes.
                if on_board(book, local_id, add, now).is_err() {
                    continue;
                }
                if card.archived {
                    on_board(book, local_id, BoardAction::Archive { id }, now)?;
                }
                place.set_name(LiveItem::Task(id), &card.card_uid);
            }
        }
    }
    // Somebody took it out. Nothing is erased here: it is put away.
    for uid in (live.removed_items.keys()).filter(|uid| !live.cards.contains_key(*uid)) {
        if let Some(item) = place.item_of(&project, uid)
            && !waiting.iter().any(|waits| waits.whole() == item)
            && let LiveItem::Task(id) = item
            && (project.board.cards.iter()).any(|card| card.id == id && !card.archived)
        {
            on_board(book, local_id, BoardAction::Archive { id }, now)?;
        }
    }

    for meeting in live.meetings.values() {
        let id = match place.item_of(&project, &meeting.meeting_uid) {
            Some(LiveItem::Meeting(id)) => id,
            Some(_) => continue,
            None => {
                // A group must not be able to name one of this project's own meetings.
                let id = joined_meeting_id(&meeting.meeting_uid);
                if project.meeting(&id).is_some() {
                    joined_meeting_id(&format!("{}\n", meeting.meeting_uid))
                } else {
                    id
                }
            }
        };
        let here = project.meeting(&id);
        // Meetings may not be shared from here. Then this is the only copy of the
        // person's own words, and an older version must not replace them.
        if here.is_some_and(|here| here.updated_at > meeting.recorded_at) {
            continue;
        }
        let (title, notes) = (
            here.filter(|_| stays(&LiveItem::MeetingTitle(id.clone())))
                .map_or_else(
                    || one_line(&meeting.title, "Meeting", MAX_MEETING_TITLE),
                    |here| here.title.clone(),
                ),
            here.filter(|_| stays(&LiveItem::MeetingNotes(id.clone())))
                .map_or_else(
                    || truncate_bytes(&meeting.notes, MAX_MEETING_NOTES),
                    |here| here.notes.clone(),
                ),
        );
        if here.is_some_and(|here| here.title == title && here.notes == notes) {
            continue;
        }
        let draft = MeetingDraft {
            id: id.clone(),
            title,
            notes,
            revision: here.map_or(0, |here| here.revision),
            add_actions: false,
            board_id: None,
        };
        if (book.save_meeting_in_zone(local_id, draft, now, &crate::user_zone())).is_ok() {
            place.set_name(LiveItem::Meeting(id), &meeting.meeting_uid);
        }
    }

    if let Some(note) = note {
        let joined = JoinedProject::live(live, note.path, note.written);
        book.set_joined(local_id, &note.home, joined, now)?;
    }
    book.add_shared_place(local_id, place, now)?;
    book.came_from(local_id, before.as_ref(), space, now)?;
    book.as_one_change(local_id, before.map_or(0, |before| before.revision))
}

fn read(book: &ProjectBook, id: &str) -> Result<Project, ProjectError> {
    book.get(id)
        .cloned()
        .ok_or_else(|| ProjectError("This project is no longer here.".into()))
}

/// Changes the board everyone sees, whatever its number is by now.
fn on_board(
    book: &mut ProjectBook,
    id: &str,
    action: BoardAction,
    now: Timestamp,
) -> Result<(), ProjectError> {
    let revision = read(book, id)?.board.revision;
    book.change_board(id, revision, action, now).map(|_| ())
}

/// Makes task `id` what the group has, but for what `stays` here. One that stands on
/// another board by now is left alone, and a reminder is only this computer's.
fn bring_task(
    book: &mut ProjectBook,
    project: &str,
    id: u64,
    card: &LiveProjectCard,
    stays: &impl Fn(&LiveItem) -> bool,
    now: Timestamp,
) -> Result<(), ProjectError> {
    let here = (read(book, project)?.board.cards)
        .into_iter()
        .find(|here| here.id == id);
    let Some(here) = here else { return Ok(()) };
    let (column, archived) = if stays(&LiveItem::Task(id)) {
        (here.column, here.archived)
    } else {
        (card.column, card.archived)
    };
    if here.archived && archived {
        return Ok(());
    }
    if here.archived {
        on_board(book, project, BoardAction::Restore { id }, now)?;
    }
    let set = BoardAction::SetTask {
        id: Some(id),
        title: if stays(&LiveItem::TaskTitle(id)) {
            here.title
        } else {
            one_line(&card.title, "Card", 120)
        },
        details: if stays(&LiveItem::TaskDetails(id)) {
            here.details
        } else {
            truncate_chars(&card.details, 2_000)
        },
        column,
        reminder: here.reminder,
    };
    on_board(book, project, set, now)?;
    if archived {
        on_board(book, project, BoardAction::Archive { id }, now)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::group::{
        ContentHash, GroupId, LwwStamp, OpHash, PersonId, ProjectSyncBody, SharedFileManifest,
        Space,
    };
    use sovra_core::projects::BoardColumn;
    use std::sync::Arc;

    const ME: PersonId = PersonId([1; 32]);

    fn kitchen(name: &str, about: &str) -> ProjectSyncBody {
        ProjectSyncBody::CreateOrUpdateMeta {
            project_uid: "uid-kitchen".into(),
            name: name.into(),
            about: about.into(),
        }
    }

    fn card(uid: &str, title: &str, archived: bool) -> ProjectSyncBody {
        ProjectSyncBody::UpsertBoardCard {
            project_uid: "uid-kitchen".into(),
            card_uid: uid.into(),
            title: title.into(),
            details: "White subway".into(),
            column: BoardColumn::ToDo,
            archived,
        }
    }

    fn meeting(notes: &str, at: i64) -> ProjectSyncBody {
        ProjectSyncBody::UpsertMeeting {
            project_uid: "uid-kitchen".into(),
            meeting_uid: "m1".into(),
            title: "Contractor call".into(),
            notes: Arc::from(notes),
            recorded_at: Timestamp(at),
        }
    }

    struct Group(LiveProjectState, u8);

    impl Group {
        fn new() -> Self {
            let empty = serde_json::json!({
                "project_uid": "uid-kitchen", "name": "", "about": "", "cards": {},
                "notes": {}, "meetings": {}, "files": {}, "space": Space::Group,
                "shared_by": "Mum", "person": ME, "latest_op": OpHash([9; 32]),
                "updated_at": 0, "from_former_member": false, "removed_items": {}
            });
            let mut group = Self(serde_json::from_value(empty).expect("live project"), 0);
            group.takes(&kitchen("Kitchen", "Shared remodel"));
            group.takes(&card("c1", "Order tiles", false));
            group.takes(&meeting("Starts Monday.", 300));
            group
        }

        fn takes(&mut self, change: &ProjectSyncBody) {
            self.1 += 1;
            let stamp = LwwStamp {
                rank: u64::from(self.1),
                at: Timestamp(i64::from(self.1)),
                op: OpHash([self.1; 32]),
            };
            self.0.apply_change(stamp, ME, "Mum", false, change);
        }
    }

    fn join(book: &mut ProjectBook, group: &Group, at: i64) -> Project {
        let mut place = SharedPlace::new(GroupId([3; 32]), Space::Group, "uid-kitchen");
        place.computer = "abc".into();
        let note = CopyNote {
            home: "/p".into(),
            path: "/p/live.md".into(),
            written: "fp".into(),
        };
        apply_live_project_to_book(book, "live-1", &group.0, place, Some(note), Timestamp(at))
            .expect("joined")
    }

    fn change(book: &mut ProjectBook, action: BoardAction) {
        let revision = book.get("live-1").expect("copy").board.revision;
        (book.change_board("live-1", revision, action, Timestamp(1_500))).expect("board");
    }

    #[test]
    fn joining_is_one_change_and_leaves_alone_what_is_only_here() {
        let mut group = Group::new();
        group.takes(&ProjectSyncBody::AttachFile {
            project_uid: "uid-kitchen".into(),
            file_uid: "f1".into(),
            manifest: SharedFileManifest {
                file_name: "floorplan.pdf".into(),
                mime_type: "application/pdf".into(),
                total_bytes: 100,
                root_hash: ContentHash([5; 32]),
                chunks: vec![ContentHash([6; 32])],
                preview_blob: None,
            },
            active: true,
        });
        // The store takes only the next revision. A join that counted each of its
        // steps could never be saved, and nothing after it was saved either.
        let mut book = ProjectBook::default();
        let first = join(&mut book, &group, 1_000);
        assert_eq!(first.revision, 1);
        assert_eq!(first.name, "Kitchen");
        assert_eq!(first.about, "Shared remodel");
        assert_eq!(first.board.cards[0].title, "Order tiles");
        assert_eq!(first.meetings[0].title, "Contractor call");
        assert_eq!(first.shared_places.len(), 1);
        assert_eq!(
            first.joined.as_ref().and_then(|j| j.live_uid()),
            Some("uid-kitchen")
        );
        assert_eq!(join(&mut book, &group, 1_001).revision, 1, "nothing is new");

        (book.add_chat("live-1", "my-chat", Timestamp(1_002))).expect("chat");
        group.takes(&kitchen("Kitchen", "Phase two"));
        let second = join(&mut book, &group, 1_003);
        assert_eq!((second.revision, second.about.as_str()), (3, "Phase two"));
        assert_eq!(second.chats, ["my-chat"]);
        assert_eq!(second.board.cards.len(), 1);
        let words = live_project_summary_markdown(&group.0);
        assert!(words.contains("Order tiles") && words.contains("floorplan.pdf"));
    }

    #[test]
    fn tasks_are_told_apart_by_what_the_group_calls_them() {
        let mut group = Group::new();
        let mut book = ProjectBook::default();
        join(&mut book, &group, 1_000);
        group.takes(&card("c1", "Order better tiles", false));
        group.takes(&card("c2", "Order tiles", false));
        group.takes(&card("c3", "Paint", true));
        let copy = join(&mut book, &group, 1_001);
        let seen: Vec<_> = (copy.board.cards.iter())
            .map(|card| (card.id, card.title.as_str(), card.archived))
            .collect();
        assert_eq!(
            seen,
            [
                (1, "Order better tiles", false),
                (2, "Order tiles", false),
                (3, "Paint", true)
            ]
        );

        // Put away, or taken out, there: put away here. Nothing is erased.
        group.takes(&card("c1", "Order better tiles", true));
        group.takes(&ProjectSyncBody::RemoveItem {
            project_uid: "uid-kitchen".into(),
            item_uid: "c2".into(),
        });
        let copy = join(&mut book, &group, 1_002);
        assert!(copy.board.cards.iter().all(|card| card.archived));
        assert_eq!(copy.board.cards.len(), 3);
    }

    #[test]
    fn what_waits_to_be_shared_is_not_overwritten_by_what_arrives() {
        let mut group = Group::new();
        let mut book = ProjectBook::default();
        let before = join(&mut book, &group, 1_000);
        change(
            &mut book,
            BoardAction::Edit {
                id: 1,
                title: "Order my tiles".into(),
                details: String::new(),
            },
        );
        book.mark_unshared(&before);
        group.takes(&kitchen("Kitchen", "Phase two"));
        group.takes(&card("c1", "Order cheap tiles", false));
        let copy = join(&mut book, &group, 2_000);
        assert_eq!(copy.board.cards[0].title, "Order my tiles");
        assert_eq!(copy.about, "Phase two");
        let waiting = &copy.shared_places[0].waiting;
        assert!(waiting.contains(&LiveItem::TaskTitle(1)));

        // Every text waits on its own: what somebody did with the task is brought.
        group.takes(&ProjectSyncBody::UpsertBoardCard {
            project_uid: "uid-kitchen".into(),
            card_uid: "c1".into(),
            title: "Order cheap tiles".into(),
            details: String::new(),
            column: BoardColumn::Done,
            archived: false,
        });
        let copy = join(&mut book, &group, 2_001);
        let card = &copy.board.cards[0];
        assert_eq!(
            (card.title.as_str(), card.column),
            ("Order my tiles", BoardColumn::Done)
        );
    }

    /// Bob was never sent what Anna wrote, so what Bob has is older, and must not
    /// replace it.
    #[test]
    fn older_words_of_other_people_do_not_replace_what_came_since() {
        let mut anna = Group::new();
        let mut book = ProjectBook::default();
        let with = |person: u8| Space::pair(ME, PersonId([person; 32]));
        let place = |space| {
            let mut place = SharedPlace::new(GroupId([3; 32]), space, "uid-kitchen");
            if space == with(4) {
                // Bob has the same task and meeting, as they were before Anna's changes.
                place.set_name(LiveItem::Task(1), "c1");
                place.set_name(LiveItem::Meeting("m1".into()), "m1");
            }
            place
        };
        let mut bring = |group: &Group, space, at| {
            apply_live_project_to_book(
                &mut book,
                "kitchen",
                &group.0,
                place(space),
                None,
                Timestamp(at),
            )
            .expect("brought")
        };
        bring(&anna, with(2), 1_000);
        let mut bob = Group::new();
        anna.takes(&kitchen("Kitchen", "Anna's rules"));
        anna.takes(&card("c1", "Anna's tiles", false));
        anna.takes(&meeting("Anna's notes", 1_001));
        let project = bring(&anna, with(2), 1_001);
        for item in [LiveItem::About, LiveItem::TaskTitle(1), LiveItem::Name] {
            assert!(project.may_read(&item, &with(2)) && !project.may_read(&item, &with(4)));
        }
        bob.takes(&card("c2", "Bob's own task", false));
        bob.takes(&meeting("Starts Monday.", 2_000));
        let project = bring(&bob, with(4), 1_002);
        assert_eq!(project.about, "Anna's rules");
        let titles: Vec<_> = (project.board.cards.iter())
            .map(|card| card.title.as_str())
            .collect();
        assert_eq!(titles, ["Anna's tiles", "Bob's own task"]);
        assert_eq!(project.meetings.len(), 1);
        assert_eq!(project.meetings[0].notes, "Anna's notes");
        assert!(project.may_read(&LiveItem::TaskTitle(2), &with(4)));
        assert!(!project.may_read(&LiveItem::TaskTitle(2), &with(2)));
    }

    /// Meetings are not shared back unless ticked, so these may be the only ones.
    #[test]
    fn newer_meeting_notes_of_ones_own_are_kept() {
        let mut group = Group::new();
        let mut book = ProjectBook::default();
        let copy = join(&mut book, &group, 1_000);
        let mine = MeetingDraft {
            id: copy.meetings[0].id.clone(),
            title: "Contractor call".into(),
            notes: "My own notes".into(),
            revision: copy.meetings[0].revision,
            add_actions: false,
            board_id: None,
        };
        (book.save_meeting("live-1", mine, Timestamp(2_000))).expect("notes");
        group.takes(&meeting("Starts Tuesday.", 1_500));
        let copy = join(&mut book, &group, 2_500);
        assert_eq!(copy.meetings[0].notes, "My own notes");
        group.takes(&meeting("Starts Friday.", 3_000));
        let copy = join(&mut book, &group, 3_500);
        assert_eq!(copy.meetings[0].notes, "Starts Friday.");
    }
}
