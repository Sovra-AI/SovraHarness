use serde_json::json;

use super::*;
use crate::group::{LwwStamp, OpHash, PersonId};
use crate::projects::{BoardAction, BoardColumn, MeetingDraft};

const FAMILY: GroupId = GroupId([3; 32]);
const WORK: GroupId = GroupId([7; 32]);
const ME: PersonId = PersonId([1; 32]);
const ANNA: PersonId = PersonId([2; 32]);
const BOB: PersonId = PersonId([4; 32]);

fn there(uid: &str, space: Space) -> LiveProjectState {
    serde_json::from_value(json!({
        "project_uid": uid, "name": "Garden", "about": "", "cards": {}, "notes": {},
        "meetings": {}, "files": {}, "space": space, "shared_by": "Mum", "person": ME,
        "latest_op": OpHash([9; 32]), "updated_at": 900, "from_former_member": false,
        "removed_items": {}
    }))
    .expect("a live project")
}

/// What the group holds once it took `changes`.
fn taken(mut there: LiveProjectState, changes: &[ProjectSyncBody]) -> LiveProjectState {
    for (n, change) in (1_u8..).zip(changes) {
        // Each one is newer than everything before it.
        let at = there.updated_at.0 + 1;
        let stamp = LwwStamp {
            rank: at.unsigned_abs(),
            at: Timestamp(at),
            op: OpHash([n; 32]),
        };
        there.apply_change(stamp, ME, "Mum", false, change);
    }
    there
}

struct Garden {
    book: ProjectBook,
    now: i64,
}

impl Garden {
    /// Two tasks, one of them archived, and one meeting.
    fn new() -> Self {
        let mut garden = Self {
            book: ProjectBook::default(),
            now: 1,
        };
        garden
            .book
            .create("garden", "Garden", Timestamp(1))
            .expect("project");
        garden.add("Buy bulbs");
        garden.add("Ask for a loan");
        garden.board(BoardAction::Archive { id: 2 });
        garden.meeting("Bank", "We owe 900");
        garden
    }

    fn project(&self) -> Project {
        self.book.get("garden").expect("project").clone()
    }

    fn tick(&mut self) -> Timestamp {
        self.now += 1;
        Timestamp(self.now)
    }

    fn board(&mut self, action: BoardAction) {
        let (revision, now) = (self.project().board.revision, self.tick());
        self.book
            .change_board("garden", revision, action, now)
            .expect("board");
    }

    fn add(&mut self, title: &str) {
        self.board(BoardAction::Add {
            title: title.into(),
            details: String::new(),
            column: BoardColumn::ToDo,
        });
    }

    fn meeting(&mut self, title: &str, notes: &str) {
        let now = self.tick();
        let revision = self.project().meeting("bank").map_or(0, |m| m.revision);
        let draft = MeetingDraft {
            id: "bank".into(),
            title: title.into(),
            notes: notes.into(),
            revision,
            add_actions: false,
            board_id: None,
        };
        self.book
            .save_meeting("garden", draft, now)
            .expect("meeting");
    }

    /// Shares it with everyone in the group, and says what went.
    fn share(&mut self, group: GroupId, choice: LiveChoice) -> Vec<ProjectSyncBody> {
        self.share_with(group, Space::Group, choice)
    }

    fn share_with(
        &mut self,
        group: GroupId,
        space: Space,
        choice: LiveChoice,
    ) -> Vec<ProjectSyncBody> {
        let project = self.project();
        let before = project.place_in(&group, &space);
        let mut place = before.map_or_else(|| project.new_place(group, space, "abc"), Clone::clone);
        place.choice = choice;
        let items = newly_shared(&project, before, choice, None);
        let sent = changes(&project, &place, &items, None);
        let now = self.tick();
        (self.book.start_sharing(&project, place, now)).expect("shared");
        sent
    }

    /// Makes a change the way the runtime does, and says what would go to `group`.
    fn then(
        &mut self,
        group: GroupId,
        held: &LiveProjectState,
        change: impl FnOnce(&mut Self),
    ) -> Vec<ProjectSyncBody> {
        self.edit(change);
        self.waiting(group, held)
    }

    /// Changes it the way the person does.
    fn edit(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.project();
        change(self);
        self.book.mark_unshared(&before);
    }

    /// The people of `space` changed it, and it was brought here.
    fn brought(&mut self, space: Space, change: impl FnOnce(&mut Self)) {
        let before = self.project();
        change(self);
        let now = self.tick();
        (self.book)
            .came_from("garden", Some(&before), space, now)
            .expect("brought");
    }

    /// What would go to the people of `space` now, and goes into `held`.
    fn goes_to(&self, space: Space, held: &mut LiveProjectState) -> Vec<ProjectSyncBody> {
        let project = self.project();
        let place = project.place_in(&FAMILY, &space).expect("a place");
        let sent = changes(&project, place, &place.waiting, Some(held));
        *held = taken(held.clone(), &sent);
        sent
    }

    fn about(&mut self, words: &str) {
        let now = self.tick();
        (self.book.set_about("garden", words, now)).expect("about");
    }

    fn rename(&mut self, name: &str) {
        let now = self.tick();
        self.book.rename("garden", name, now).expect("renamed");
    }

    /// Shared with Anna and, separately, with Bob. What each of them has.
    fn with_anna_and_bob() -> (Self, LiveProjectState, LiveProjectState) {
        let mut garden = Self::new();
        let mut both = [with(ANNA), with(BOB)].into_iter().map(|space| {
            let sent = garden.share_with(FAMILY, space, LiveChoice::default());
            taken(there("garden", space), &sent)
        });
        let (annas, bobs) = (both.next().expect("Anna"), both.next().expect("Bob"));
        drop(both);
        (garden, annas, bobs)
    }

    fn waiting(&self, group: GroupId, held: &LiveProjectState) -> Vec<ProjectSyncBody> {
        let project = self.project();
        let place = project.place_in(&group, &Space::Group).expect("a place");
        changes(&project, place, &place.waiting, Some(held))
    }
}

fn with(person: PersonId) -> Space {
    Space::pair(ME, person)
}

const ALL: LiveChoice = LiveChoice {
    meetings: true,
    archived: true,
};

fn text(changes: &[ProjectSyncBody]) -> String {
    serde_json::to_string(changes).expect("changes")
}

#[test]
fn a_first_share_has_no_meeting_and_no_archived_task_unless_ticked() {
    let sent = Garden::new().share(FAMILY, LiveChoice::default());
    let words = text(&sent);
    assert!(words.contains("Buy bulbs"));
    for private in ["Bank", "900", "loan"] {
        assert!(!words.contains(private), "{private} was sent");
    }
    let preview = LivePreview::of(&sent);
    assert_eq!(preview.in_words().as_deref(), Some("the name and 1 task"));

    let sent = Garden::new().share(FAMILY, ALL);
    let preview = LivePreview::of(&sent);
    assert_eq!(preview.archived, ["Ask for a loan"]);
    assert_eq!(preview.meetings, ["Bank"]);
    assert_eq!(
        preview.in_words().as_deref(),
        Some("the name, 1 task, 1 archived task and 1 meeting")
    );
}

#[test]
fn files_chats_code_and_other_boards_never_go() {
    let mut garden = Garden::new();
    let source = crate::projects::ProjectSource {
        path: "/home/alice/taxes.pdf".into(),
        kind: crate::projects::SourceKind::File,
        on: true,
        shared: false,
    };
    (garden
        .book
        .add_sources("garden", None, vec![source], Timestamp(50)))
    .expect("file");
    (garden
        .book
        .add_chat("garden", "private-chat", Timestamp(51)))
    .expect("chat");
    let mut project = garden.project();
    project.code_projects.push("secret-repo".into());
    let mut other = project.board.clone();
    other.id = "b2".into();
    other.cards[0].title = "On another board".into();
    project.extra_boards.push(other);
    let place = SharedPlace::new(FAMILY, Space::Group, "garden");
    let words = text(&changes(
        &project,
        &place,
        &newly_shared(&project, None, ALL, None),
        None,
    ));
    assert!(words.contains("Buy bulbs"));
    for private in ["taxes", "private-chat", "secret-repo", "another board"] {
        assert!(!words.contains(private), "{private} was sent");
    }
}

#[test]
fn later_changes_keep_to_what_was_ticked() {
    let mut garden = Garden::new();
    let sent = garden.share(FAMILY, LiveChoice::default());
    let held = taken(there("garden", Space::Group), &sent);
    let sent = garden.then(FAMILY, &held, |garden| {
        garden.meeting("Bank", "We owe 1200");
        garden.add("Dig a pond");
    });
    assert_eq!(LivePreview::of(&sent).tasks, ["Dig a pond"]);
    assert!(!text(&sent).contains("1200"));

    let mut garden = Garden::new();
    garden.share(FAMILY, ALL);
    let sent = garden.then(FAMILY, &held, |garden| {
        garden.meeting("Bank", "We owe 1200");
    });
    assert!(text(&sent).contains("1200"));
}

#[test]
fn ticking_meetings_later_sends_only_them() {
    let mut garden = Garden::new();
    garden.share(FAMILY, LiveChoice::default());
    let sent = garden.share(
        FAMILY,
        LiveChoice {
            meetings: true,
            archived: false,
        },
    );
    // Sending the task again would undo what somebody in the group did to it.
    assert_eq!(
        LivePreview::of(&sent),
        LivePreview {
            meetings: vec!["Bank".into()],
            ..LivePreview::default()
        }
    );
    assert_eq!(garden.project().shared_places.len(), 1);
}

#[test]
fn what_the_group_has_already_does_not_go_again() {
    let mut garden = Garden::new();
    let sent = garden.share(FAMILY, ALL);
    let held = taken(there("garden", Space::Group), &sent);
    let project = garden.project();
    let mut place = project.shared_places[0].clone();
    place.choice.meetings = false;
    // Meetings are ticked again. Somebody wrote in the group's one meanwhile.
    let mut newer = held.clone();
    let uid = place.name_of(&LiveItem::Meeting("bank".into()));
    let meeting = newer.meetings.get_mut(&uid).expect("the meeting");
    meeting.notes = Arc::from("Paid back");
    meeting.recorded_at = Timestamp(500);
    let items = newly_shared(&project, Some(&place), ALL, Some(&newer));
    assert!(items.is_empty(), "this copy would undo it: {items:?}");

    // Sharing everything anew sends only what differs.
    let all = newly_shared(&project, None, ALL, Some(&held));
    assert_eq!(
        changes(&project, &project.shared_places[0], &all, Some(&held)),
        []
    );
}

#[test]
fn archiving_a_shared_task_puts_it_away_for_everyone_and_tells_nothing_new() {
    let mut garden = Garden::new();
    let sent = garden.share(FAMILY, LiveChoice::default());
    let held = taken(there("garden", Space::Group), &sent);
    let sent = garden.then(FAMILY, &held, |garden| {
        garden.board(BoardAction::Edit {
            id: 1,
            title: "Buy bulbs with the 900 from the bank".into(),
            details: String::new(),
        });
        garden.board(BoardAction::Archive { id: 1 });
    });
    let [
        ProjectSyncBody::UpsertBoardCard {
            title,
            archived: true,
            ..
        },
    ] = sent.as_slice()
    else {
        panic!("the task is put away: {sent:?}");
    };
    assert_eq!(title, "Buy bulbs");

    // The group put it away already, or never had it: there is nothing to say.
    let held = taken(held, &sent);
    assert_eq!(garden.waiting(FAMILY, &held), []);
    let never = there("garden", Space::Group);
    assert_eq!(garden.waiting(FAMILY, &never), []);

    let sent = garden.then(FAMILY, &held, |garden| {
        garden.board(BoardAction::Restore { id: 1 });
    });
    assert_eq!(
        LivePreview::of(&sent).tasks,
        ["Buy bulbs with the 900 from the bank"]
    );
}

#[test]
fn a_change_waits_at_every_place_until_that_place_took_it() {
    let (mut garden, mut annas, mut bobs) = Garden::with_anna_and_bob();
    garden.edit(|garden| garden.add("Dig a pond"));
    let sent = garden.project();
    let anna = (sent.place_in(&FAMILY, &with(ANNA)).expect("Anna")).clone();
    let now = garden.tick();
    (garden
        .book
        .set_not_shared("garden", &anna, "No internet.", now))
    .expect("told");
    let project = garden.project();
    let place = project.place(&anna).expect("Anna");
    assert_eq!(place.not_shared(), Some("No internet."));

    // One more change while the first one is on its way goes on waiting.
    garden.edit(|garden| garden.add("Plant a tree"));
    let now = garden.tick();
    (garden.book.set_shared(&anna, &sent, now)).expect("shared");
    let waiting = LivePreview::of(&garden.goes_to(with(ANNA), &mut annas)).tasks;
    assert_eq!(waiting, ["Plant a tree"]);
    let waiting = LivePreview::of(&garden.goes_to(with(BOB), &mut bobs)).tasks;
    assert_eq!(waiting, ["Dig a pond", "Plant a tree"]);
    let project = garden.project();
    assert!(project.place(&anna).expect("Anna").not_shared().is_none());
}

#[test]
fn a_second_group_is_refused_whatever_became_of_the_first_one() {
    let mut garden = Garden::new();
    garden.share(FAMILY, LiveChoice::default());
    let refused = |garden: &mut Garden| {
        let project = garden.project();
        assert!(!project.may_be_for(WORK));
        let place = project.new_place(WORK, Space::Group, "abc");
        let why = (garden.book.start_sharing(&project, place, Timestamp(90)))
            .expect_err("a second group")
            .0;
        assert!(why.contains("one group at most"), "{why}");
        assert_eq!(garden.project(), project, "nothing was written down");
    };
    refused(&mut garden);
    (garden
        .book
        .forget_shared_group("garden", FAMILY, Timestamp(91)))
    .expect("over");
    refused(&mut garden);
    // Family may have it again, and other people there, too.
    garden.share(FAMILY, LiveChoice::default());
    garden.share_with(FAMILY, with(ANNA), LiveChoice::default());
    assert_eq!(garden.project().shared_places.len(), 2);
}

/// Regression: renaming a project sent its instructions along, and moving a task what
/// stood in it, whoever had written that.
#[test]
fn what_anna_wrote_does_not_go_on_to_bob_with_another_change() {
    let (mut garden, mut annas, mut bobs) = Garden::with_anna_and_bob();
    garden.brought(with(ANNA), |garden| {
        garden.about("Anna's rules");
        garden.board(BoardAction::Edit {
            id: 1,
            title: "Anna's bulbs".into(),
            details: "Anna's shop".into(),
        });
        garden.add("Anna's own task");
    });
    for space in [with(ANNA), with(BOB)] {
        let project = garden.project();
        let place = project.place_in(&FAMILY, &space).expect("a place");
        assert!(
            place.waiting.is_empty(),
            "what arrives is not sent by itself"
        );
    }
    garden.edit(|garden| {
        garden.rename("Garden 2027");
        for id in [1, 3] {
            let column = BoardColumn::Done;
            garden.board(BoardAction::Move { id, column });
        }
    });
    let sent = garden.goes_to(with(BOB), &mut bobs);
    assert!(!text(&sent).contains("Anna"), "{sent:?}");
    assert_eq!(
        (bobs.name.as_str(), bobs.about.as_str()),
        ("Garden 2027", "")
    );
    let task = bobs.cards.values().next().expect("his task");
    assert_eq!(bobs.cards.len(), 1, "he never had hers");
    assert_eq!(
        (task.title.as_str(), task.details.as_str(), task.column),
        ("Buy bulbs", "", BoardColumn::Done)
    );
    // Anna gets the new name and the moves, and keeps her words.
    garden.goes_to(with(ANNA), &mut annas);
    assert_eq!(annas.name, "Garden 2027");
    assert_eq!(annas.cards.len(), 2);

    // What the person changes is theirs, and goes to both. Nothing else does.
    garden.edit(|garden| {
        garden.board(BoardAction::Edit {
            id: 3,
            title: "My words for it".into(),
            details: String::new(),
        });
    });
    for (space, held) in [(with(BOB), &mut bobs), (with(ANNA), &mut annas)] {
        garden.goes_to(space, held);
        assert!(
            held.cards
                .values()
                .any(|card| card.title == "My words for it")
        );
    }
    garden.edit(|garden| garden.about("My rules"));
    garden.goes_to(with(BOB), &mut bobs);
    assert_eq!(bobs.about, "My rules");
    assert!(!serde_json::to_string(&bobs).expect("json").contains("Anna"));
}

#[test]
fn the_name_goes_without_the_instructions_and_the_other_way_round() {
    let (mut garden, _, mut bobs) = Garden::with_anna_and_bob();
    garden.brought(with(ANNA), |garden| garden.rename("Anna's name"));
    garden.edit(|garden| garden.about("My rules"));
    garden.goes_to(with(BOB), &mut bobs);
    assert_eq!(
        (bobs.name.as_str(), bobs.about.as_str()),
        ("Garden", "My rules")
    );
}

/// Each text on its own, wherever the task went meanwhile and whoever still has it.
#[test]
fn whose_words_they_are_is_known_wherever_they_go() {
    let (mut garden, _, mut bobs) = Garden::with_anna_and_bob();
    garden.brought(with(ANNA), |garden| garden.add("Anna's own task"));
    // To another board and back again, and the title stays hers when the details change.
    garden.edit(|garden| {
        let now = garden.tick();
        (garden.book)
            .create_board("garden", "later", "Later", 0, now)
            .expect("board");
        let first = garden.project().board.id;
        for (from, to) in [(first.as_str(), "later"), ("later", first.as_str())] {
            let now = garden.tick();
            let project = garden.project();
            let revision = (project.find_card(3)).expect("the task").0.revision;
            let column = BoardColumn::InProgress;
            (garden.book)
                .move_card_to_board("garden", from, revision, 3, to, column, now)
                .expect("moved");
        }
        garden.board(BoardAction::Edit {
            id: 3,
            title: "Anna's own task".into(),
            details: "My details".into(),
        });
    });
    assert!(!text(&garden.goes_to(with(BOB), &mut bobs)).contains("Anna"));
    assert_eq!(
        held_back(
            &garden.project(),
            &garden.project().shared_places[1],
            Some(&bobs)
        ),
        1
    );

    // Nor once Anna's copy is over, and the project is shared with Bob anew.
    for index in [0, 0] {
        let place = garden.project().shared_places[index].clone();
        let now = garden.tick();
        (garden.book)
            .forget_shared_place("garden", Some(&place), now)
            .expect("over");
    }
    let sent = garden.share_with(FAMILY, with(BOB), ALL);
    assert!(!text(&sent).contains("Anna"), "{sent:?}");
    assert!(text(&sent).contains("Buy bulbs"));
    let sent = garden.share_with(FAMILY, with(ANNA), ALL);
    assert!(text(&sent).contains("Anna's own task"), "she may have hers");
}

#[test]
fn tasks_made_out_of_annas_meeting_are_annas() {
    let (mut garden, _, mut bobs) = Garden::with_anna_and_bob();
    garden.share_with(FAMILY, with(BOB), ALL);
    garden.brought(with(ANNA), |garden| {
        garden.meeting("Anna's talk", "- [ ] Ask Anna's lawyer");
    });
    garden.edit(|garden| {
        let now = garden.tick();
        let meeting = garden.project().meeting("bank").expect("meeting").clone();
        let draft = MeetingDraft {
            id: meeting.id,
            title: meeting.title,
            notes: meeting.notes,
            revision: meeting.revision,
            add_actions: true,
            board_id: None,
        };
        (garden.book.save_meeting("garden", draft, now)).expect("tasks");
    });
    let project = garden.project();
    let made = project.board.cards.last().expect("a task");
    assert!(made.title.contains("lawyer") && made.details.contains("Anna's talk"));
    let sent = garden.goes_to(with(BOB), &mut bobs);
    assert!(!text(&sent).contains("Anna"), "{sent:?}");
    // The same in a project that is shared with nobody yet.
    assert!(!project.may_read(&LiveItem::TaskTitle(made.id), &with(BOB)));
    assert!(project.may_read(&LiveItem::TaskTitle(made.id), &with(ANNA)));
}

#[test]
fn a_text_sent_by_hand_keeps_the_mark_of_whoever_wrote_it() {
    let (mut garden, ..) = Garden::with_anna_and_bob();
    let of = |project: &Project, item| {
        (project.words_from(&item)).map(|from| (from.group, from.seen_by))
    };
    assert_eq!(
        of(&garden.project(), LiveItem::About),
        Some((FAMILY, SeenBy::Everyone)),
        "the person's own words, in a project that is for Family"
    );
    garden.brought(with(ANNA), |garden| {
        let now = garden.tick();
        (garden.book.set_about("garden", "As Anna says", now)).expect("instructions");
    });
    assert_eq!(
        of(&garden.project(), LiveItem::About),
        Some((FAMILY, SeenBy::Only(with(ANNA))))
    );
    assert_eq!(of(&Garden::new().project(), LiveItem::About), None);
}

#[test]
fn a_project_shared_by_others_first_goes_on_without_their_words() {
    let mut garden = Garden::new();
    garden.share_with(FAMILY, with(ANNA), LiveChoice::default());
    garden.brought(with(ANNA), |garden| {
        garden.rename("Anna's name");
        garden.about("Anna's rules");
    });
    let sent = garden.share_with(FAMILY, with(BOB), LiveChoice::default());
    let preview = LivePreview::of(&sent);
    assert_eq!(preview.name.as_deref(), Some("Shared project"));
    assert_eq!((preview.about.as_str(), preview.tasks.len()), ("", 1));
    let project = garden.project();
    let place = project.place_in(&FAMILY, &with(BOB)).expect("Bob");
    assert_eq!(held_back(&project, place, None), 2);
}

/// What is given to an AI whose answers more people see.
#[test]
fn a_project_is_read_without_what_others_wrote_for_fewer_people() {
    let mut garden = Garden::new();
    garden.share_with(FAMILY, with(ANNA), LiveChoice::default());
    garden.brought(with(ANNA), |garden| {
        garden.about("Anna's rules");
        garden.add("Anna's task");
    });
    garden.edit(|garden| {
        garden.add("Mine");
    });
    let project = garden.project();
    assert_eq!(project.without_words_for(|_| false), None, "all of it");
    let left = (project.without_words_for(|space| space != with(BOB))).expect("without Anna's");
    let all = serde_json::to_string(&left.all_cards().collect::<Vec<_>>()).expect("json");
    assert!(all.contains("Mine") && !all.contains("Anna"), "{all}");
    assert_eq!(left.about, "");
    assert!(!left.guidance().contains("Anna"));
    assert_eq!(left.revision, project.revision);
    // A text the person wrote over is theirs, so nothing is missing any more.
    garden.edit(|garden| garden.about("My rules"));
    let hidden = |project: &Project| project.without_words_for(|space| space != with(BOB));
    assert_eq!(
        hidden(&garden.project()).expect("the task").about,
        "My rules"
    );
}

/// Saved by a version that let one project be in two groups.
#[test]
fn a_saved_project_in_two_groups_is_for_neither() {
    let mut garden = Garden::new();
    garden.share(FAMILY, LiveChoice::default());
    let mut saved = serde_json::to_value(garden.project()).expect("json");
    let mut second = saved["shared_places"][0].clone();
    second["group"] = json!(WORK);
    saved["shared_places"]
        .as_array_mut()
        .expect("places")
        .push(second);
    let project: Project = serde_json::from_value(saved).expect("it still opens");
    for group in [FAMILY, WORK] {
        assert_eq!(
            project.cannot_take(group),
            Some(super::super::NotFor::TwoGroups)
        );
        assert!(!project.may_be_for(group));
    }
    assert_eq!((project.only_group(), project.its_group()), (None, None));

    // Also once one of them, or both, are over. Words of both are still in it.
    let mut book = ProjectBook::new(vec![project]);
    for group in [WORK, FAMILY] {
        let left = (book.forget_shared_group("garden", group, Timestamp(90))).expect("over");
        assert!(!left.may_be_for(FAMILY) && !left.may_be_for(WORK));
    }
}

#[test]
fn a_project_shared_nowhere_writes_nothing_down() {
    let mut garden = Garden::new();
    let before = garden.project();
    garden.add("Dig a pond");
    assert!(garden.book.mark_unshared(&before).is_none());
    assert!(garden.project().unplaced.is_empty());
}

#[test]
fn a_place_saved_before_the_ticks_sends_neither_meetings_nor_archived_tasks() {
    let old = json!({ "group": FAMILY, "project_uid": "garden" });
    let place: SharedPlace = serde_json::from_value(old).expect("an old place");
    assert_eq!(place, SharedPlace::new(FAMILY, Space::Group, "garden"));
    assert_eq!(place.choice, LiveChoice::default());
    // And an unused one is saved as it was, so an older Sovra reads it, too.
    let saved = serde_json::to_value(&place).expect("json");
    // Their order depends on which crates are built together.
    let keys: BTreeSet<_> = (saved.as_object().expect("object").keys())
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from(["choice", "group", "project_uid", "space"])
    );
}

/// A copy the way the version before places were written down saved it.
fn older_copy(group: &GroupId) -> (ProjectBook, String) {
    let id = joined_id(group, &Space::Group, "garden");
    let mut book = ProjectBook::default();
    book.create(&id, "Garden", Timestamp(1)).expect("copy");
    let joined = JoinedProject {
        shared: format!("live:garden:{}", OpHash([9; 32]).to_hex()),
        by: "Mum".into(),
        note: "/p/live.md".into(),
        written: String::new(),
    };
    (book.set_joined(&id, std::path::Path::new("/p"), joined, Timestamp(2))).expect("joined");
    (book, id)
}

#[test]
fn the_ids_of_copies_are_the_ones_older_versions_made() {
    let whole = |group| joined_id(&group, &Space::Group, "garden");
    for group in [FAMILY, WORK] {
        // Written out as it was: a saved copy is found by this very ID.
        let old = ContentHash::of(format!("{}:garden", group.to_hex()).as_bytes());
        assert_eq!(whole(group), format!("live-{}", &old.to_hex()[..20]));
    }
    let pair = joined_id(&FAMILY, &Space::pair(ME, ANNA), "garden");
    assert_ne!(pair, whole(FAMILY));
}

#[test]
fn an_older_copy_finds_exactly_its_own_group() {
    for (own, other) in [(FAMILY, WORK), (WORK, FAMILY)] {
        let (mut book, id) = older_copy(&own);
        let project = book.get(&id).expect("copy").clone();
        assert_eq!(project.unplaced_uid(), Some("garden"));
        let held = [other, own].map(|group| SharedPlace::new(group, Space::Group, "garden"));
        let found = exact_place(&project, &held).expect("its group").clone();
        assert_eq!(found.group, own);
        assert_eq!(
            exact_place(&project, &held[..1]),
            None,
            "only the wrong one"
        );

        // What was changed before its group was known goes there, and nowhere else.
        (book.change_board(
            &id,
            0,
            BoardAction::Add {
                title: "Dig a pond".into(),
                details: String::new(),
                column: BoardColumn::ToDo,
            },
            Timestamp(3),
        ))
        .expect("task");
        book.mark_unshared(&project);
        assert!(!book.get(&id).expect("copy").unplaced.is_empty());
        let placed = (book.set_found_place(&id, found, Timestamp(4))).expect("placed");
        assert!(placed.unplaced.is_empty());
        assert_eq!(placed.shared_places.len(), 1);
        assert_eq!(
            placed.shared_places[0].waiting,
            BTreeSet::from(LiveItem::whole_task(1))
        );
        // The task was written here. The name was not, and is for nobody else.
        assert!(placed.may_read(&LiveItem::TaskTitle(1), &with(ANNA)));
        assert!(!placed.may_read(&LiveItem::Name, &with(ANNA)));
        assert!(placed.may_read(&LiveItem::Name, &Space::Group));
    }
}

#[test]
fn an_older_copy_that_fits_two_places_goes_nowhere() {
    let (book, id) = older_copy(&FAMILY);
    let held = [Space::Group, Space::pair(ME, ANNA)]
        .map(|space| SharedPlace::new(FAMILY, space, "garden"));
    assert_eq!(exact_place(book.get(&id).expect("copy"), &held), None);
}

#[test]
fn a_group_that_was_left_is_forgotten_and_not_looked_for_again() {
    let (mut book, id) = older_copy(&FAMILY);
    let place = SharedPlace::new(FAMILY, Space::Group, "garden");
    book.set_found_place(&id, place, Timestamp(3))
        .expect("placed");
    let left = (book.forget_shared_group(&id, FAMILY, Timestamp(4))).expect("left");
    assert_eq!(left.shared_places, []);
    assert_eq!(left.unplaced_uid(), None, "it is an ordinary project now");
    assert!(left.joined.is_some(), "and still says whose it was");
}

#[test]
fn tasks_added_in_a_copy_never_take_the_name_of_another_one() {
    let mut place = SharedPlace::new(FAMILY, Space::Group, "garden");
    let owners = place.name_of(&LiveItem::Task(4));
    assert_eq!(owners, "garden:card:4", "as older versions name them");
    place.computer = "abc".into();
    assert_ne!(place.name_of(&LiveItem::Task(4)), owners);
    place.set_name(LiveItem::Task(4), &owners);
    assert_eq!(place.name_of(&LiveItem::Task(4)), owners);
    let long = LiveItem::Meeting("m".repeat(200));
    assert!(place.name_of(&long).len() <= MAX_PROJECT_UID_BYTES);
}

#[test]
fn an_older_copy_knows_its_tasks_by_their_titles() {
    let (mut book, id) = older_copy(&FAMILY);
    for title in ["Buy bulbs", "Mine only"] {
        let revision = book.get(&id).expect("copy").board.revision;
        let add = BoardAction::Add {
            title: title.into(),
            details: String::new(),
            column: BoardColumn::ToDo,
        };
        book.change_board(&id, revision, add, Timestamp(3))
            .expect("task");
    }
    let card = |uid: &str, title: &str| ProjectSyncBody::UpsertBoardCard {
        project_uid: "garden".into(),
        card_uid: uid.into(),
        title: title.into(),
        details: String::new(),
        column: BoardColumn::ToDo,
        archived: false,
    };
    // Task 2 is another one there than here.
    let held = taken(
        there("garden", Space::Group),
        &[
            card("garden:card:1", "Plan"),
            card("garden:card:2", "buy bulbs"),
        ],
    );
    let mut place = SharedPlace::new(FAMILY, Space::Group, "garden");
    place.computer = "abc".into();
    name_by_title(&mut place, book.get(&id).expect("copy"), &held);
    assert_eq!(place.name_of(&LiveItem::Task(1)), "garden:card:2");
    assert!(!held.cards.contains_key(&place.name_of(&LiveItem::Task(2))));
}

#[test]
fn a_reminder_is_only_this_computers() {
    let before = Garden::new().project();
    let mut after = before.clone();
    after.board.cards[0].reminder = Some(crate::LocalTime::new(20_000, 9, 0));
    assert!(touched(&before, &after).is_empty());
    after.board.cards[0].column = BoardColumn::Done;
    assert_eq!(
        touched(&before, &after),
        BTreeSet::from([LiveItem::Task(1)])
    );
}

/// What Sovra writes down about the sharing by itself is no change of the work. Everything
/// else is, also where the sharing itself changed: whom it is shared with decides who may
/// read it.
#[test]
fn writing_down_how_sharing_went_changes_nothing_in_the_work() {
    let mut garden = Garden::new();
    garden.share(FAMILY, LiveChoice::default());
    garden.edit(|garden| garden.add("Water the roses"));
    let place = garden.project().shared_places[0].clone();
    assert!(!place.waiting.is_empty());

    let waiting = garden.project();
    let now = garden.tick();
    let failed = (garden.book)
        .set_not_shared("garden", &place, "Groups is closed.", now)
        .expect("written");
    let now = garden.tick();
    let shared = (garden.book.set_shared(&place, &failed, now)).expect("written");
    assert!(shared.revision > failed.revision && failed.revision > waiting.revision);
    assert!(waiting.is_same_work(&failed) && waiting.is_same_work(&shared));

    for change in [
        |garden: &mut Garden| garden.add("Cut the hedge"),
        |garden: &mut Garden| garden.about("Roses only"),
        |garden: &mut Garden| garden.rename("Yard"),
        |garden: &mut Garden| {
            garden.share_with(FAMILY, with(ANNA), LiveChoice::default());
        },
        |garden: &mut Garden| {
            let now = garden.tick();
            (garden.book.forget_shared_group("garden", FAMILY, now)).expect("forgotten");
        },
        |garden: &mut Garden| {
            let now = garden.tick();
            garden.book.delete("garden", now).expect("deleted");
        },
    ] {
        let before = garden.project();
        change(&mut garden);
        assert!(!before.is_same_work(&garden.project()));
    }
}
