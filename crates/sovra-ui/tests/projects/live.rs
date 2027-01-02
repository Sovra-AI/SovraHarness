//! Sharing a project live: what the sheet says will go, and what the page says when it
//! did not.
use gpui_kit::test::TestWindowExt as _;
use sovra_core::group::{GroupId, PersonId, ShareRequestId, Space};
use sovra_core::projects::{
    BoardAction, BoardColumn, FromOthers, LiveChoice, LiveItem, MeetingDraft, SharedPlace,
};

use super::*;
use crate::groups::membership;

const DAD_PERSON: PersonId = PersonId([20; 32]);

/// One open task, one archived one and a meeting.
fn garden() -> Project {
    let mut book = ProjectBook::default();
    book.create("garden", "Garden", Timestamp(1))
        .expect("project");
    for (revision, title) in [(0, "Order seeds"), (1, "Old quarrel")] {
        let add = BoardAction::Add {
            title: title.into(),
            details: String::new(),
            column: BoardColumn::ToDo,
        };
        (book.change_board("garden", revision, add, Timestamp(2))).expect("task");
    }
    (book.change_board("garden", 2, BoardAction::Archive { id: 2 }, Timestamp(3)))
        .expect("archived");
    let meeting = MeetingDraft {
        id: "m1".into(),
        revision: 0,
        title: "Money talk".into(),
        notes: "We are short this month.".into(),
        add_actions: false,
        board_id: None,
    };
    book.save_meeting("garden", meeting, Timestamp(4))
        .expect("meeting")
}

const WORK: GroupId = GroupId([7; 32]);

/// Shared live with everyone in Family.
fn familys_garden() -> Project {
    let mut project = garden();
    project.for_group = Some(family().group);
    let place = SharedPlace::new(family().group, Space::Group, "garden");
    project.shared_places.push(place);
    project
}

fn work_projects() -> ProjectGroup {
    let mut work = family();
    work.group = WORK;
    work.name = "Work".into();
    ProjectGroup {
        me: MUM,
        audience: ProjectAudience::of(&work, &MUM).expect("Mum belongs to Work"),
        projects: Vec::new(),
    }
}

/// Family is on screen and listed first.
fn groups(page: &Page, cx: &mut TestAppContext) {
    let dad = vec![(DAD_PERSON, "Dad".to_owned())];
    let mut family = membership("Family", 0, 2, true);
    family.others.clone_from(&dad);
    let mut work = membership("Work", 7, 2, false);
    work.others = dad;
    group_tells(page, cx, GroupEvent::Memberships(vec![family, work]));
    group_tells(
        page,
        cx,
        GroupEvent::ProjectGroups(vec![family_projects(Vec::new())]),
    );
}

fn with_work(page: &Page, cx: &mut TestAppContext) {
    groups(page, cx);
    let both = vec![family_projects(Vec::new()), work_projects()];
    group_tells(page, cx, GroupEvent::ProjectGroups(both));
}

fn open_sheet(page: &Page, cx: &mut TestAppContext) {
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.pick(cx, "project-more", "project-share-live");
    drain(page);
}

fn label(page: &Page, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) -> String {
    let id = id.into();
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.find(id).label().unwrap_or_default().to_owned()
    })
    .expect("headless window")
}

fn ticked(page: &Page, cx: &mut TestAppContext, id: &'static str) -> Option<bool> {
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.find(id).checked()
    })
    .expect("headless window")
}

fn drain(page: &Page) -> Vec<Command> {
    std::iter::from_fn(|| page.commands.try_recv().ok()).collect()
}

/// The group, the people, the ticks, the version read through and the request.
type Asked = (
    GroupId,
    Space,
    LiveChoice,
    Option<u64>,
    Option<ShareRequestId>,
);

/// What was asked of the groups.
fn shared(page: &Page) -> Vec<Asked> {
    drain(page)
        .into_iter()
        .filter_map(|command| match command {
            Command::Group(GroupCommand::In { group, command }) => match *command {
                GroupCommand::ShareProjectLive {
                    project_id,
                    space,
                    choice,
                    reviewed,
                    request_id,
                } if project_id == "garden" => Some((group, space, choice, reviewed, request_id)),
                other => panic!("{other:?}"),
            },
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn the_sheet_says_what_goes_and_meetings_and_archived_tasks_start_unticked(
    cx: &mut TestAppContext,
) {
    let project = garden();
    let page = open(cx, 1280., 900., vec![project.clone()]);
    groups(&page, cx);
    open_sheet(&page, cx);
    page.click(cx, ("share-sheet-group", 0usize));

    let summary = "share-sheet-live-summary";
    assert_eq!(label(&page, cx, summary), "Will send: the name and 1 task.");
    assert_eq!(ticked(&page, cx, "share-sheet-live-meetings"), Some(false));
    assert_eq!(ticked(&page, cx, "share-sheet-live-archived"), Some(false));
    assert_eq!(
        label(&page, cx, "share-sheet-live-not-sent"),
        "Not sent: notes, files, chats, saved work, code and reminders."
    );
    assert!(!page.shows(cx, "share-sheet-live-details"));
    page.click(cx, "share-sheet-live-more");
    assert!(page.shows(cx, "share-sheet-live-details"));

    page.click(cx, "share-sheet-live-meetings");
    page.click(cx, "share-sheet-live-archived");
    assert_eq!(
        label(&page, cx, summary),
        "Will send: the name, 1 task, 1 archived task and 1 meeting."
    );
    // A tick is for the people who were chosen when it was made.
    page.click(cx, ("share-sheet-person", 0usize));
    assert_eq!(ticked(&page, cx, "share-sheet-live-meetings"), Some(false));
    page.click(cx, "share-sheet-everyone");

    page.click(cx, "share-sheet-submit");
    let sent = shared(&page);
    let [(group, Space::Group, choice, reviewed, Some(request))] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(*group, family().group);
    assert_eq!(*choice, LiveChoice::default());
    assert_eq!(*reviewed, Some(project.revision));

    // The group took it. That is not the same as somebody having it.
    group_tells(
        &page,
        cx,
        GroupEvent::Shared {
            group: *group,
            group_name: "Family".into(),
            request_id: Some(*request),
        },
    );
    assert!(!page.shows(cx, "group-share-sheet"));
    let said = label(&page, cx, "share-sheet-toast");
    assert!(said.contains("when their Sovra is open"), "{said}");
}

#[gpui_kit::test]
fn a_project_that_is_shared_already_sends_only_what_is_ticked_now(cx: &mut TestAppContext) {
    let mut project = garden();
    let place = SharedPlace::new(family().group, Space::Group, "garden");
    project.shared_places.push(place);
    let page = open(cx, 1280., 900., vec![project]);
    groups(&page, cx);
    open_sheet(&page, cx);
    let disabled = |page: &Page, cx: &mut TestAppContext| {
        cx.update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.find("share-sheet-submit").disabled()
        })
        .expect("headless window")
    };
    assert_eq!(disabled(&page, cx), Some(true), "there is nothing to send");
    page.click(cx, "share-sheet-live-meetings");
    let said = label(&page, cx, "share-sheet-live-summary");
    assert!(said.ends_with("Will also send: 1 meeting."), "{said}");
    assert_ne!(disabled(&page, cx), Some(true));
}

/// Work was looked at last, so it is listed first.
fn work_on_screen(page: &Page, cx: &mut TestAppContext) {
    let both = vec![
        membership("Family", 0, 2, false),
        membership("Work", 7, 2, true),
    ];
    group_tells(page, cx, GroupEvent::Memberships(both));
    let known = vec![family_projects(Vec::new()), work_projects()];
    group_tells(page, cx, GroupEvent::ProjectGroups(known));
}

/// Regression: the sheet opened with Work chosen, only because Work was looked at last.
/// One press on Share sent the family's trip there, live.
#[gpui_kit::test]
fn the_group_that_was_looked_at_last_does_not_get_the_project(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 900., vec![garden()]);
    work_on_screen(&page, cx);
    open_sheet(&page, cx);
    page.click(cx, "share-sheet-submit");
    assert_eq!(shared(&page), [], "nobody chose Work");
    let said = label(&page, cx, "share-sheet-choose-group");
    assert!(said.starts_with("Choose a group first."), "{said}");
    assert!(!page.shows(cx, "share-sheet-live-summary"));

    page.click(cx, ("share-sheet-group", 1usize));
    assert!(!page.shows(cx, "share-sheet-choose-group"));
    assert!(page.shows(cx, "share-sheet-live-summary"));
    page.click(cx, "share-sheet-submit");
    let sent = shared(&page);
    assert!(
        matches!(sent.as_slice(), [(group, Space::Group, ..)] if *group == family().group),
        "{sent:?}"
    );
}

#[gpui_kit::test]
fn a_project_of_the_family_opens_on_family_while_work_is_on_screen(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 900., vec![familys_garden()]);
    work_on_screen(&page, cx);
    open_sheet(&page, cx);
    assert!(!page.shows(cx, "share-sheet-choose-group"));
    assert!(!page.shows(cx, "share-sheet-not-for-group"));
    assert!(page.shows(cx, "share-sheet-live-summary"));
    page.click(cx, "share-sheet-live-meetings");
    page.click(cx, "share-sheet-submit");
    let sent = shared(&page);
    assert!(
        matches!(sent.as_slice(), [(group, ..)] if *group == family().group),
        "{sent:?}"
    );
}

/// Regression: a project for Family could be shared with Work, and was refused only once
/// everything was filled in.
#[gpui_kit::test]
fn another_group_is_refused_when_it_is_chosen_and_gets_a_copy_instead(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 900., vec![familys_garden()]);
    with_work(&page, cx);
    open_sheet(&page, cx);
    // It opens on the group it is for.
    assert!(page.shows(cx, "share-sheet-live-summary"));
    assert!(!page.shows(cx, "share-sheet-not-for-group"));
    assert!(
        !page.shows(cx, "share-sheet-live-one-group"),
        "that is settled"
    );

    page.click(cx, ("share-sheet-group", 1usize));
    let why = label(&page, cx, "share-sheet-not-for-group");
    assert!(
        why.starts_with("This project is for Family. A project is for one group at most."),
        "{why}"
    );
    assert!(why.contains("send Work a one-time copy"), "{why}");
    for gone in [
        "share-sheet-submit",
        "share-sheet-everyone",
        "share-sheet-live-summary",
        "share-sheet-project-live",
    ] {
        assert!(!page.shows(cx, gone), "{gone} would lead nowhere");
    }

    page.click(cx, "share-sheet-copy-instead");
    settle(cx);
    assert!(!page.shows(cx, "group-share-sheet"));
    assert!(page.shows(cx, "project-share-audience"));
    assert!(page.shows(cx, "project-share-other-group"));
    assert_eq!(shared(&page), [], "nothing goes before it was read");
    page.click(cx, "project-share-prepare");
    assert!(matches!(
        page.asked().as_slice(),
        [ProjectCommand::PrepareShare { id, .. }] if id == "garden"
    ));
    // Back on the group it is for, all is as before.
    open_sheet(&page, cx);
    assert!(page.shows(cx, "share-sheet-submit"));
}

#[gpui_kit::test]
fn the_first_share_says_that_the_project_is_for_that_group_from_then_on(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 900., vec![garden()]);
    with_work(&page, cx);
    open_sheet(&page, cx);
    for (index, name) in [(1usize, "Work"), (0, "Family")] {
        page.click(cx, ("share-sheet-group", index));
        let said = label(&page, cx, "share-sheet-live-one-group");
        assert!(said.contains(&format!("is for {name} only")), "{said}");
        assert!(said.contains("one-time copy"), "{said}");
    }
}

#[gpui_kit::test]
fn a_copy_from_nobody_knows_where_is_refused_for_every_group(cx: &mut TestAppContext) {
    let mut project = garden();
    project.joined = Some(JoinedProject {
        shared: OpHash([9; 32]).to_hex(),
        by: "Dad".into(),
        note: "/gone/dad.md".into(),
        written: String::new(),
    });
    let page = open(cx, 1280., 900., vec![project]);
    with_work(&page, cx);
    open_sheet(&page, cx);
    for index in [0usize, 1] {
        page.click(cx, ("share-sheet-group", index));
        let why = label(&page, cx, "share-sheet-not-for-group");
        assert!(why.starts_with("Sovra can't tell which group"), "{why}");
        assert!(page.shows(cx, "share-sheet-copy-instead"));
    }
}

/// Saved by a version that let one project be in two groups.
#[gpui_kit::test]
fn a_project_in_two_groups_says_that_nothing_is_sent(cx: &mut TestAppContext) {
    let mut project = familys_garden();
    let place = SharedPlace::new(WORK, Space::Group, "garden");
    project.shared_places.push(place);
    let page = open(cx, 1280., 900., vec![project]);
    with_work(&page, cx);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    for (index, name) in [(0usize, "Family"), (1, "Work")] {
        let said = label(&page, cx, ("project-live-text", index));
        assert!(
            said.starts_with(&format!("Not shared with {name} any more.")),
            "{said}"
        );
        assert!(said.contains("one group at most"), "{said}");
        // Trying again would not help, and ending it does.
        assert!(!page.shows(cx, ("project-live-retry", index)));
        assert!(page.shows(cx, ("project-live-stop", index)));
    }
}

#[gpui_kit::test]
fn what_others_wrote_for_other_people_is_said_to_stay_here(cx: &mut TestAppContext) {
    let mut project = familys_garden();
    let anna = Space::pair(PersonId([10; 32]), PersonId([30; 32]));
    project.about = "Anna's rules".into();
    project.from_others.push(FromOthers {
        space: anna,
        items: [LiveItem::About, LiveItem::TaskTitle(1)].into(),
    });
    let page = open(cx, 1280., 900., vec![project.clone()]);
    groups(&page, cx);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    let said = label(&page, cx, ("project-live-text", 0usize));
    assert!(
        said.ends_with("What others wrote for other people is not."),
        "{said}"
    );

    // Shared with Dad for the first time: the list has nothing of Anna's.
    open_sheet(&page, cx);
    page.click(cx, ("share-sheet-person", 0usize));
    let said = label(&page, cx, "share-sheet-live-held-back");
    assert!(said.starts_with("2 things stay here"), "{said}");
    assert_eq!(
        label(&page, cx, "share-sheet-live-summary"),
        "Will send: the name."
    );
}

/// Regression: with another group on screen, "Just Dad" went to everyone in the group.
#[gpui_kit::test]
fn just_one_person_is_never_everyone(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 900., vec![garden()]);
    groups(&page, cx);
    open_sheet(&page, cx);
    page.click(cx, ("share-sheet-group", 0usize));
    page.click(cx, ("share-sheet-person", 0usize));
    page.click(cx, "share-sheet-submit");
    let sent = shared(&page);
    let [(_, space, ..)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(*space, Space::pair(PersonId([10; 32]), DAD_PERSON));
}

#[gpui_kit::test]
fn nothing_goes_when_it_is_not_clear_who_one_person_is(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 900., vec![garden()]);
    groups(&page, cx);
    open_sheet(&page, cx);
    // Nothing is known yet about who this is in Work.
    page.click(cx, ("share-sheet-group", 1usize));
    page.click(cx, ("share-sheet-person", 0usize));
    let why = label(&page, cx, "share-sheet-live-unknown");
    assert!(why.contains("who you are in that group"), "{why}");
    page.click(cx, "share-sheet-submit");
    assert_eq!(shared(&page), []);
}

#[gpui_kit::test]
fn the_sheet_fits_the_smallest_window_and_large_text(cx: &mut TestAppContext) {
    let parts = [
        "share-sheet-live-summary",
        "share-sheet-live-one-group",
        "share-sheet-live-meetings",
        "share-sheet-live-archived",
        "share-sheet-live-not-sent",
        "share-sheet-live-more",
        "share-sheet-submit",
    ];
    the_sheet_fits(cx, &garden(), 0, &parts);
}

#[gpui_kit::test]
fn a_refused_group_fits_the_smallest_window_and_large_text(cx: &mut TestAppContext) {
    let parts = ["share-sheet-not-for-group", "share-sheet-copy-instead"];
    the_sheet_fits(cx, &familys_garden(), 1, &parts);
}

/// Opens the sheet, chooses a group and reaches each of `parts` in every kind of window.
fn the_sheet_fits(
    cx: &mut TestAppContext,
    project: &Project,
    group: usize,
    parts: &[&'static str],
) {
    for (width, height, scale) in [(640., 420., 100), (640., 420., 200), (2560., 1440., 100)] {
        let page = open(cx, width, height, vec![project.clone()]);
        with_work(&page, cx);
        cx.update_window(page.window.into(), |_, window, cx| {
            page.shell
                .update(cx, |shell, cx| shell.select_tab(NavTab::Projects, cx));
            window.render_frame(cx);
            window.scroll(
                "projects-page",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-200.))),
                cx,
            );
            window.render_frame(cx);
            window.click(("project-card", 0usize), cx);
        })
        .expect("headless window");
        settle(cx);
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        page.click(cx, "project-more");
        cx.update_window(page.window.into(), |_, window, cx| {
            // In a small window the menu scrolls, too.
            for _ in 0..40 {
                window.render_frame(cx);
                let menu = window.find("project-more-actions").bounds();
                let item = window.find("project-share-live").bounds();
                if item.bottom() <= menu.bottom() && item.bottom() <= window.viewport_size().height
                {
                    break;
                }
                window.scroll(
                    "project-more-actions",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-40.))),
                    cx,
                );
            }
        })
        .expect("headless window");
        page.click(cx, "project-share-live");
        page.click(cx, ("share-sheet-group", group));
        cx.update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            let room = window.viewport_size();
            assert!(
                window.try_find("group-share-sheet-panel").is_some(),
                "{width}x{height}@{scale}: the sheet opens"
            );
            let panel = window.find("group-share-sheet-panel").bounds();
            assert!(
                panel.left() >= px(0.)
                    && panel.right() <= room.width
                    && panel.top() >= px(0.)
                    && panel.bottom() <= room.height,
                "{width}x{height}@{scale}: {panel:?}"
            );
            for id in parts.iter().copied() {
                // Everything is reached by scrolling down, and nothing is cut off.
                for _ in 0..60 {
                    let item = window.find(id).bounds();
                    if item.bottom() <= panel.bottom() {
                        break;
                    }
                    window.scroll(
                        "group-share-sheet-panel",
                        gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-60.))),
                        cx,
                    );
                    window.render_frame(cx);
                }
                let item = window.find(id).bounds();
                assert!(
                    item.left() >= panel.left()
                        && item.right() <= panel.right()
                        && item.bottom() <= panel.bottom(),
                    "{width}x{height}@{scale}: {id} {item:?} in {panel:?}"
                );
            }
        })
        .expect("headless window");
    }
}

#[gpui_kit::test]
fn a_change_that_was_not_shared_is_said_on_the_page_until_it_is(cx: &mut TestAppContext) {
    let mut project = garden();
    let mut place = SharedPlace::new(family().group, Space::Group, "garden");
    place.waiting.insert(LiveItem::About);
    place.problem = Some("The disk is full.".into());
    project.shared_places.push(place.clone());
    let page = open(cx, 1280., 900., vec![project.clone()]);
    groups(&page, cx);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    let text = ("project-live-text", 0usize);
    assert_eq!(
        label(&page, cx, text),
        "Saved here, not shared yet with Family. The disk is full."
    );
    page.see(cx, ("project-board", 0usize));
    assert!(page.shows(cx, text), "also where the change was made");
    page.asked();
    page.click(cx, ("project-live-retry", 0usize));
    assert_eq!(page.asked(), [ProjectCommand::ShareWaiting]);

    project.shared_places[0].waiting.clear();
    project.shared_places[0].problem = None;
    project.revision += 1;
    page.tell(cx, ProjectEvent::Changed(Box::new(project)));
    assert!(!page.shows(cx, text), "it is shared now");
    page.click(cx, "project-overview");
    let said = label(&page, cx, text);
    assert!(said.starts_with("Shared live with Family."), "{said}");

    page.asked();
    page.click(cx, ("project-live-stop", 0usize));
    assert!(page.asked().is_empty(), "it asks first");
    page.click(cx, ("project-live-stop", 0usize));
    let asked = page.asked();
    let [
        ProjectCommand::StopSharing {
            id,
            place: Some(stopped),
        },
    ] = asked.as_slice()
    else {
        panic!("{asked:?}");
    };
    assert!(id == "garden" && stopped.same(&place));
}

#[gpui_kit::test]
fn an_older_copy_without_a_group_says_that_nothing_was_sent(cx: &mut TestAppContext) {
    let mut project = garden();
    project.joined = Some(JoinedProject {
        shared: format!("live:garden:{}", OpHash([9; 32]).to_hex()),
        by: "Dad".into(),
        note: "/gone/live.md".into(),
        written: String::new(),
    });
    let page = open(cx, 1280., 900., vec![project.clone()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    let text = ("project-live-text", 0usize);
    assert!(
        !page.shows(cx, text),
        "nothing was changed, so nothing waits"
    );
    (project.unplaced).insert(LiveItem::About);
    project.revision += 1;
    page.tell(cx, ProjectEvent::Changed(Box::new(project)));
    assert!(label(&page, cx, text).contains("nothing was sent"));
}
