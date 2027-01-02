//! Sharing from the pages of a person in two groups: no press sends anything to a group
//! only because it was looked at last.

use sovra_core::chat_group::{ChatGroupEvent, FromGroup, SeenBy};
use sovra_core::group::Space;
use sovra_core::skills::{Skill, SkillEvent, SkillKind};
use sovra_core::teams::{TeamEvent, TeamMember};
use sovra_core::{LocalZone, ScheduleCadence, ScheduleEvent, ScheduleItem, ScheduleStatus};

use super::*;

const WORK: GroupId = GroupId([7; 32]);

fn my_skill() -> Skill {
    let mut skill = (sovra_core::skills::builtin_skills().into_iter())
        .find(|skill| skill.kind == SkillKind::Procedure)
        .expect("Sovra comes with a skill of instructions");
    skill.name = "weekly-menu".into();
    skill.title = "Plan a weekly menu".into();
    skill.instructions = "Ask what is in the fridge.".into();
    skill.aliases = Vec::new();
    skill.builtin = false;
    skill
}

fn my_helper() -> TeamMember {
    TeamMember {
        id: "gardener".into(),
        name: "Gardener".into(),
        icon: "🌱".into(),
        role: "Garden helper".into(),
        tagline: "Knows our garden".into(),
        instructions: "Water the roses on Sundays.".into(),
        expertise: Vec::new(),
        conductor: false,
        active: true,
        builtin: false,
        personality: None,
    }
}

fn my_schedule() -> ScheduleItem {
    ScheduleItem {
        id: "s1".into(),
        name: "Bin night".into(),
        cadence: ScheduleCadence::Daily {
            hour: 19,
            minute: 0,
        },
        prompt: "Say that the bins go out.".into(),
        send: None,
        research: None,
        status: ScheduleStatus::Active,
        created_at: Timestamp(1_000),
        next_run_at: Timestamp(86_400_000),
        tz_offset_minutes: 0,
        due_local: None,
        from_group: None,
    }
}

struct Desk {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
}

impl Desk {
    /// Mum, with something of her own on every page, and Family on screen.
    fn open(cx: &mut TestAppContext, more: &[sovra_core::group::GroupSummary]) -> Self {
        let (window, shell, commands, events) = open(cx, 1280., 2400.);
        let mut mine = membership("Family", 0, 2, true);
        mine.others = vec![(PersonId([20; 32]), "Dad".into())];
        let mut groups = vec![mine];
        groups.extend_from_slice(more);
        group_event(&events, GroupEvent::Memberships(groups));
        group_event(
            &events,
            GroupEvent::Loaded {
                this_computer: MUM,
                group: Some(family()),
            },
        );
        for event in [
            Event::Artifacts(ArtifactEvent::Loaded(vec![mums_letter()])),
            Event::Skills(SkillEvent::Loaded {
                skills: vec![my_skill()],
                issues: Vec::new(),
            }),
            Event::Teams(TeamEvent::Loaded {
                members: vec![my_helper()],
            }),
            Event::Schedule(ScheduleEvent::Snapshot {
                schedules: vec![my_schedule()],
                runs: Vec::new(),
                zone: LocalZone::utc(),
            }),
        ] {
            events.send_blocking(event).expect("the shell listens");
        }
        settle(cx);
        drain(&commands);
        Self {
            window,
            shell,
            commands,
            events,
        }
    }

    fn act(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&Entity<Shell>, &mut gpui_kit::Window, &mut gpui_kit::App),
    ) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            act(&self.shell, window, cx);
            window.render_frame(cx);
        })
        .expect("window open");
        settle(cx);
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) {
        let id = id.into();
        self.act(cx, |_, window, cx| window.click(id, cx));
    }

    fn there(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) -> bool {
        let id = id.into();
        let mut there = false;
        self.act(cx, |_, window, _| there = window.try_find(id).is_some());
        there
    }

    fn label(&self, cx: &mut TestAppContext, id: &'static str) -> String {
        let mut label = String::new();
        self.act(cx, |_, window, _| {
            label = (window.find(id).label().unwrap_or_default()).to_owned();
        });
        label
    }

    fn chosen(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) -> bool {
        let id = id.into();
        let mut chosen = false;
        self.act(cx, |_, window, _| {
            chosen = window.find(id).checked() == Some(true);
        });
        chosen
    }

    /// An answer in the open chat that can hold what `from` says.
    fn answer(&self, cx: &mut TestAppContext, from: FromGroup) {
        self.act(cx, |shell, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.send_prompt_text("When does the ferry leave?", window, cx);
            });
        });
        let (session_id, message) = self.shell.read_with(cx, |shell, _| {
            let state = shell.workspace();
            (state.session_id.clone(), state.messages[0].id.clone())
        });
        let using = ChatGroupEvent::Using {
            session_id: session_id.clone(),
            message: Some(message),
            from,
        };
        (self.events.send_blocking(Event::ChatGroup(using))).expect("the shell listens");
        reply(&self.events, &session_id, "At nine, from the east pier.");
        settle(cx);
        self.go(cx, NavTab::Chat);
    }

    /// The letter, as an AI wrote it with what `from` says.
    fn letter(&self, cx: &mut TestAppContext, from: FromGroup) {
        let mut letter = mums_letter();
        letter.source.mark_from(Some(from));
        let loaded = Event::Artifacts(ArtifactEvent::Loaded(vec![letter]));
        self.events
            .send_blocking(loaded)
            .expect("the shell listens");
        settle(cx);
        self.go(cx, NavTab::Artifacts);
    }

    /// The one command that was sent, and the group it is for.
    fn went(&self) -> (GroupId, GroupCommand) {
        let mut sent = self.sent();
        let (Some(GroupCommand::In { group, command }), true) = (sent.pop(), sent.is_empty())
        else {
            panic!("one thing goes to one group");
        };
        (group, *command)
    }

    fn sent(&self) -> Vec<GroupCommand> {
        drain(&self.commands)
            .into_iter()
            .filter_map(|command| match command {
                Command::Group(command) => Some(command),
                _ => None,
            })
            .collect()
    }

    /// The group answers what the sheet sent, which closes it.
    fn taken(&self, cx: &mut TestAppContext, sent: &[GroupCommand]) {
        let [GroupCommand::In { group, command }] = sent else {
            panic!("{sent:?}");
        };
        let request_id = match &**command {
            GroupCommand::ShareTemplate { request_id, .. }
            | GroupCommand::ShareArtifact { request_id, .. } => *request_id,
            // A note says that it is on its way, and does not wait.
            _ => None,
        };
        let answer = GroupEvent::Shared {
            group: *group,
            group_name: "Work".into(),
            request_id,
        };
        group_event(&self.events, answer);
        settle(cx);
        assert!(!self.there(cx, "group-share-sheet"));
    }

    /// Opens the page, and what there is on it to share.
    fn go(&self, cx: &mut TestAppContext, page: NavTab) {
        self.act(cx, |shell, window, cx| {
            shell.update(cx, |shell, cx| {
                if page == NavTab::Artifacts {
                    shell.open_artifact("art-letter", cx);
                } else {
                    shell.select_tab(page, cx);
                }
            });
            window.render_frame(cx);
            if page == NavTab::Team {
                window.click(("team-member", 0usize), cx);
            }
        });
        self.sent();
    }
}

/// The page, its one press that shares, and the one that opens the sheet.
fn pages() -> [(NavTab, gpui_kit::ElementId, gpui_kit::ElementId); 3] {
    [
        (
            NavTab::Skills,
            ("skill-share", 0usize).into(),
            ("skill-share-sheet", 0usize).into(),
        ),
        (
            NavTab::Team,
            ("team-member-share", 0usize).into(),
            ("team-member-share-sheet", 0usize).into(),
        ),
        (
            NavTab::Artifacts,
            "artifact-share-group".into(),
            "artifact-share-sheet".into(),
        ),
    ]
}

/// Regression: **Share with my group** sent a helper or a skill to the group that was
/// looked at last, without saying which.
#[gpui_kit::test]
fn one_press_shares_only_when_there_is_one_group(cx: &mut TestAppContext) {
    let desk = Desk::open(cx, &[]);
    for (page, one_press, _) in pages() {
        desk.go(cx, page);
        desk.click(cx, one_press);
        let sent = desk.sent();
        assert!(
            matches!(
                sent.as_slice(),
                [GroupCommand::In { group, command }]
                    if *group == family().group
                        && matches!(
                            **command,
                            GroupCommand::ShareTemplate { .. } | GroupCommand::ShareArtifact { .. }
                        )
            ),
            "{page:?}: {sent:?}"
        );
    }

    let desk = Desk::open(cx, &[membership("Work", 7, 3, false)]);
    for (page, one_press, choose) in pages() {
        desk.go(cx, page);
        assert!(!desk.there(cx, one_press), "{page:?} cannot know which");
        desk.click(cx, choose);
        assert!(desk.there(cx, "group-share-sheet"), "{page:?}");
        desk.click(cx, "share-sheet-submit");
        assert_eq!(desk.sent(), [], "{page:?}: nobody chose a group");
        desk.click(cx, ("share-sheet-group", 1usize));
        desk.click(cx, "share-sheet-submit");
        let sent = desk.sent();
        assert!(
            matches!(sent.as_slice(), [GroupCommand::In { group: WORK, .. }]),
            "{page:?}: {sent:?}"
        );
        desk.taken(cx, &sent);
    }
}

#[gpui_kit::test]
fn a_schedule_and_a_reply_ask_which_group(cx: &mut TestAppContext) {
    let desk = Desk::open(cx, &[membership("Work", 7, 3, false)]);
    desk.act(cx, |shell, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.send_prompt_text("When does the ferry leave?", window, cx);
        });
    });
    for (page, choose) in [
        (NavTab::Chat, ("share-message-sheet", 0usize)),
        (NavTab::Schedules, ("schedule-share", 0)),
    ] {
        desk.go(cx, page);
        desk.click(cx, choose);
        desk.click(cx, "share-sheet-submit");
        assert_eq!(desk.sent(), [], "{page:?}: nobody chose a group");
        desk.click(cx, ("share-sheet-group", 1usize));
        desk.click(cx, "share-sheet-submit");
        let sent = desk.sent();
        assert!(
            matches!(sent.as_slice(), [GroupCommand::In { group: WORK, .. }]),
            "{page:?}: {sent:?}"
        );
        desk.taken(cx, &sent);
    }
}

/// Everyone in Family has the letter as it was before Mum changed it.
fn letter_shared_before(desk: &Desk, cx: &mut TestAppContext) -> OpHash {
    let mut shared = dads_list();
    shared.author = MUM;
    shared.person = Some(PersonId([10; 32]));
    shared.origin = "art-letter".into();
    shared.title = mums_letter().title;
    shared.content = "An older letter".into();
    let original = shared.id;
    group_event(&desk.events, GroupEvent::Artifacts(vec![shared]));
    settle(cx);
    original
}

/// Changes to something shared already go to the group that has it, by name.
#[gpui_kit::test]
fn changes_go_back_to_the_group_that_has_it(cx: &mut TestAppContext) {
    let desk = Desk::open(cx, &[membership("Work", 7, 3, false)]);
    let original = letter_shared_before(&desk, cx);
    desk.go(cx, NavTab::Artifacts);
    desk.click(cx, "artifact-share-group");
    let sent = desk.sent();
    let [GroupCommand::In { group, command }] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(*group, family().group);
    assert!(matches!(
        &**command,
        GroupCommand::ShareArtifact { new_version_of: Some(id), .. } if *id == original
    ));
}

/// They go to the people who have the version before, as the command says itself.
#[gpui_kit::test]
fn changes_to_what_one_person_has_name_that_person(cx: &mut TestAppContext) {
    let just_dad = Space::pair(PersonId([10; 32]), PersonId([20; 32]));
    for space in [just_dad, Space::Group] {
        let desk = Desk::open(cx, &[membership("Work", 7, 3, false)]);
        let mut shared = dads_list();
        shared.author = MUM;
        shared.person = Some(PersonId([10; 32]));
        shared.origin = "art-letter".into();
        shared.title = mums_letter().title;
        shared.content = "An older letter".into();
        shared.space = space;
        group_event(&desk.events, GroupEvent::Artifacts(vec![shared.clone()]));
        settle(cx);
        desk.go(cx, NavTab::Artifacts);
        desk.click(cx, "artifact-share-group");
        let sent = desk.sent();
        let [GroupCommand::In { group, command }] = sent.as_slice() else {
            panic!("{sent:?}");
        };
        assert_eq!(*group, family().group);
        assert!(
            matches!(
                &**command,
                GroupCommand::ShareArtifact {
                    new_version_of: Some(id),
                    space: Some(to),
                    ..
                } if *id == shared.id && *to == space
            ),
            "{command:?}"
        );
    }
}

/// What a button on a group's page does is for that group, also when another one has just
/// been asked for and is on its way to the screen.
#[gpui_kit::test]
fn a_button_is_for_the_group_whose_page_it_is_on(cx: &mut TestAppContext) {
    let desk = Desk::open(cx, &[membership("Work", 7, 3, false)]);
    let mut note = dads_detail();
    note.author = MUM;
    note.person = Some(PersonId([10; 32]));
    group_event(&desk.events, GroupEvent::Knowledge(vec![note.clone()]));
    settle(cx);
    desk.go(cx, NavTab::Groups);
    for (button, does) in [
        (
            ("groups-withdraw", 0usize).into(),
            GroupCommand::Withdraw { detail: note.id },
        ),
        ("groups-check-now".into(), GroupCommand::CheckNow),
    ] {
        let button: gpui_kit::ElementId = button;
        desk.act(cx, |_, window, cx| window.click(button.clone(), cx));
        let sent = desk.sent();
        let [GroupCommand::In { group, command }] = sent.as_slice() else {
            panic!("{button}: {sent:?}");
        };
        assert_eq!((*group, &**command), (family().group, &does));
    }
}

/// What is written on a group's own page goes to the group that page shows, also when
/// another one has just been asked for.
#[gpui_kit::test]
fn a_note_goes_to_the_group_whose_page_it_was_written_on(cx: &mut TestAppContext) {
    let desk = Desk::open(cx, &[membership("Work", 7, 3, false)]);
    desk.go(cx, NavTab::Groups);
    desk.act(cx, |_, window, cx| {
        window.click("groups-share-input", cx);
        window.input("The ferry leaves at nine", cx);
        window.render_frame(cx);
        window.click("groups-share", cx);
    });
    let sent = desk.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [GroupCommand::In { group, command }]
                if *group == family().group
                    && matches!(&**command, GroupCommand::Share { with: None, .. })
        ),
        "{sent:?}"
    );
}

/// Regression: a new version went to everyone who had the one before, whoever was chosen
/// on the sheet.
#[gpui_kit::test]
fn a_new_version_for_one_person_is_not_sent_to_the_whole_group(cx: &mut TestAppContext) {
    let desk = Desk::open(cx, &[]);
    let original = letter_shared_before(&desk, cx);
    for (chosen, goes_on) in [
        ("share-sheet-everyone".into(), Some(original)),
        (("share-sheet-person", 0usize).into(), None),
    ] {
        let chosen: gpui_kit::ElementId = chosen;
        desk.go(cx, NavTab::Artifacts);
        desk.click(cx, "artifact-share-sheet");
        desk.click(cx, chosen.clone());
        desk.click(cx, "share-sheet-submit");
        let sent = desk.sent();
        let [GroupCommand::In { command, .. }] = sent.as_slice() else {
            panic!("{chosen}: {sent:?}");
        };
        let GroupCommand::ShareArtifact { new_version_of, .. } = &**command else {
            panic!("{chosen}: {command:?}");
        };
        assert_eq!(*new_version_of, goes_on, "{chosen}");
        desk.taken(cx, &sent);
    }
}

fn written_with(group: GroupId, seen_by: SeenBy) -> FromGroup {
    FromGroup { group, seen_by }
}

fn mum_and_dad() -> Space {
    Space::pair(PersonId([10; 32]), PersonId([20; 32]))
}

/// Regression: an answer written with Family's notes went to Work with one press, and
/// nothing said that it can hold Family's words.
#[gpui_kit::test]
fn the_sheet_says_when_the_group_has_not_seen_what_it_was_written_with(cx: &mut TestAppContext) {
    let familys = written_with(family().group, SeenBy::Everyone);
    for (page, sheet) in [
        (NavTab::Chat, ("share-message-sheet", 1usize).into()),
        (NavTab::Artifacts, "artifact-share-sheet".into()),
        (NavTab::Schedules, ("schedule-share", 0usize).into()),
    ] {
        let sheet: gpui_kit::ElementId = sheet;
        let desk = Desk::open(cx, &[membership("Work", 7, 3, false)]);
        match page {
            NavTab::Chat => desk.answer(cx, familys),
            NavTab::Artifacts => desk.letter(cx, familys),
            _ => {
                let mut schedule = my_schedule();
                schedule.from_group = Some(familys);
                let snapshot = Event::Schedule(ScheduleEvent::Snapshot {
                    schedules: vec![schedule],
                    runs: Vec::new(),
                    zone: LocalZone::utc(),
                });
                (desk.events.send_blocking(snapshot)).expect("the shell listens");
                settle(cx);
                desk.go(cx, page);
            }
        }
        desk.click(cx, sheet);
        desk.click(cx, ("share-sheet-group", 0usize));
        assert!(!desk.there(cx, "share-sheet-not-seen"), "{page:?}");
        assert_eq!(desk.label(cx, "share-sheet-submit"), "Share", "{page:?}");

        desk.click(cx, ("share-sheet-group", 1usize));
        assert_eq!(
            desk.label(cx, "share-sheet-not-seen"),
            "This was written with what Family shares. Work has not seen that.",
            "{page:?}"
        );
        assert_eq!(
            desk.label(cx, "share-sheet-submit"),
            "Share with Work anyway",
            "{page:?}"
        );
        assert_eq!(desk.sent(), [], "{page:?}");
        // It stays the person's decision, and takes no more presses than before.
        desk.click(cx, "share-sheet-submit");
        assert_eq!(desk.went().0, WORK, "{page:?}");
    }
}

/// What only Mum and Dad have seen of Family is for Dad, and not for everyone there.
#[gpui_kit::test]
fn the_sheet_says_when_only_some_people_of_the_group_have_seen_it(cx: &mut TestAppContext) {
    let desk = Desk::open(cx, &[]);
    desk.answer(
        cx,
        written_with(family().group, SeenBy::Only(mum_and_dad())),
    );
    desk.click(cx, ("share-message-sheet", 1usize));
    assert_eq!(
        desk.label(cx, "share-sheet-not-seen"),
        "This was written with what only some people in Family have seen. Everyone there would \
         see this."
    );
    assert_eq!(
        desk.label(cx, "share-sheet-submit"),
        "Share with Family anyway"
    );
    desk.click(cx, ("share-sheet-person", 0usize));
    assert!(!desk.there(cx, "share-sheet-not-seen"));
    desk.click(cx, "share-sheet-submit");
    let (group, command) = desk.went();
    assert_eq!(group, family().group);
    assert!(matches!(command, GroupCommand::Share { with: Some(_), .. }));
}

/// Regression: **Share with Work** on an answer or on something saved sent it at once.
#[gpui_kit::test]
fn one_press_says_so_first_when_the_group_has_not_seen_it(cx: &mut TestAppContext) {
    let old_club = written_with(GroupId([9; 32]), SeenBy::Everyone);
    for from_the_chat in [true, false] {
        // This computer is in no group of that name any more.
        let desk = Desk::open(cx, &[]);
        if from_the_chat {
            desk.answer(cx, old_club);
            desk.click(cx, ("share-message", 1usize));
        } else {
            desk.letter(cx, old_club);
            desk.click(cx, "artifact-share-group");
        }
        assert_eq!(desk.sent(), [], "chat: {from_the_chat}");
        assert!(desk.chosen(cx, ("share-sheet-group", 0usize)));
        assert_eq!(
            desk.label(cx, "share-sheet-not-seen"),
            "This was written with what another group shares. Family has not seen that."
        );
        desk.click(cx, "share-sheet-submit");
        assert_eq!(desk.went().0, family().group);
    }

    // The group that was pressed is the one on the sheet, and not the one it came from.
    let desk = Desk::open(cx, &[membership("Work", 7, 3, false)]);
    desk.answer(cx, written_with(family().group, SeenBy::Everyone));
    desk.click(cx, ("share-message", 1usize));
    desk.click(cx, ("share-message-to", 101usize));
    assert_eq!(desk.sent(), []);
    assert!(desk.chosen(cx, ("share-sheet-group", 1usize)));
    assert!(desk.there(cx, "share-sheet-not-seen"));
    desk.click(cx, "share-sheet-close");

    // What Family has seen goes to Family with one press, as before.
    desk.click(cx, ("share-message", 1usize));
    desk.click(cx, ("share-message-to", 100usize));
    assert!(!desk.there(cx, "group-share-sheet"));
    assert_eq!(desk.went().0, family().group);
}

/// **Share your changes** goes to the people who have the version before, on the sheet too.
#[gpui_kit::test]
fn changes_with_words_they_have_not_seen_keep_their_people(cx: &mut TestAppContext) {
    for (space, seen_by, one_press) in [
        (mum_and_dad(), SeenBy::Only(mum_and_dad()), true),
        (mum_and_dad(), SeenBy::Me, false),
        (Space::Group, SeenBy::Only(mum_and_dad()), false),
    ] {
        let desk = Desk::open(cx, &[membership("Work", 7, 3, false)]);
        let mut shared = dads_list();
        shared.author = MUM;
        shared.person = Some(PersonId([10; 32]));
        shared.origin = "art-letter".into();
        shared.title = mums_letter().title;
        shared.content = "An older letter".into();
        shared.space = space;
        group_event(&desk.events, GroupEvent::Artifacts(vec![shared.clone()]));
        settle(cx);
        desk.letter(cx, written_with(family().group, seen_by));
        desk.click(cx, "artifact-share-group");
        if !one_press {
            assert_eq!(desk.sent(), [], "{space:?} {seen_by:?}");
            assert!(desk.there(cx, "share-sheet-not-seen"));
            desk.click(cx, "share-sheet-submit");
        }
        let (group, command) = desk.went();
        assert_eq!(group, family().group);
        assert!(
            matches!(
                command,
                GroupCommand::ShareArtifact {
                    new_version_of: Some(id),
                    space: Some(to),
                    ..
                } if id == shared.id && to == space
            ),
            "{space:?} {seen_by:?}: {command:?}"
        );
    }
}
