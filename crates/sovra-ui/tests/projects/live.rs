//! Sharing a project live: what the sheet says will go, and what the page says when it
//! did not.
use gpui_kit::test::TestWindowExt as _;
use sovra_core::group::{GroupId, PersonId, ShareRequestId, Space};
use sovra_core::projects::{BoardAction, BoardColumn, LiveChoice, MeetingDraft, SharedPlace};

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

    let summary = "share-sheet-live-summary";
    assert_eq!(label(&page, cx, summary), "Will send: the name and 1 task.");
    assert_eq!(ticked(&page, cx, "share-sheet-live-meetings"), Some(false));
    assert_eq!(ticked(&page, cx, "share-sheet-live-archived"), Some(false));
    assert!(page.shows(cx, "share-sheet-live-not-sent"));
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

/// Regression: with another group on screen, "Just Dad" went to everyone in the group.
#[gpui_kit::test]
fn just_one_person_is_never_everyone(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 900., vec![garden()]);
    groups(&page, cx);
    open_sheet(&page, cx);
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
    for (width, height, scale) in [(640., 420., 100), (640., 420., 200), (2560., 1440., 100)] {
        let page = open(cx, width, height, vec![garden()]);
        groups(&page, cx);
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
            for id in [
                "share-sheet-live-summary",
                "share-sheet-live-meetings",
                "share-sheet-live-archived",
                "share-sheet-live-not-sent",
                "share-sheet-live-more",
                "share-sheet-submit",
            ] {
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
    place.waiting.insert(sovra_core::projects::LiveItem::About);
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
    (project.unplaced).insert(sovra_core::projects::LiveItem::About);
    project.revision += 1;
    page.tell(cx, ProjectEvent::Changed(Box::new(project)));
    assert!(label(&page, cx, text).contains("nothing was sent"));
}
