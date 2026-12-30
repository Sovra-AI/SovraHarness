//! The page of one project: a few of everything, with the way to all of it.
use super::*;
use gpui_kit::component::{Theme, ThemeMode};
use sovra_core::projects::{BoardAction, BoardColumn, MeetingDraft};

/// A project with more of everything than its page shows.
fn busy() -> Project {
    let mut book = ProjectBook::new(vec![kitchen()]);
    for (revision, title) in ["Pick tiles", "Call the plumber", "Order taps", "Paint"]
        .into_iter()
        .enumerate()
    {
        book.change_board(
            "kitchen",
            revision as u64,
            BoardAction::Add {
                title: format!("{title} {}", "and then some more ".repeat(5))
                    .trim()
                    .into(),
                details: String::new(),
                column: BoardColumn::ToDo,
            },
            Timestamp(20),
        )
        .expect("the card is added");
    }
    for index in 0..4 {
        book.save_meeting(
            "kitchen",
            MeetingDraft {
                id: format!("visit-{index}"),
                title: format!("Site visit {index} {}", "w".repeat(80)),
                revision: 0,
                notes: "Measure the wall".into(),
                add_actions: false,
            },
            Timestamp(30 + index),
        )
        .expect("the meeting is saved");
    }
    book.get("kitchen").expect("the project exists").clone()
}

const PARTS: [&str; 5] = [
    "project-part-chats",
    "project-part-files",
    "project-part-tasks",
    "project-part-meetings",
    "project-part-artifacts",
];

#[gpui_kit::test]
fn the_parts_of_a_project_keep_their_order_and_fit_every_window(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for project in [busy(), garden()] {
            let full = project.id == "kitchen";
            let page = open(cx, width, height, vec![project]);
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
                window.render_frame(cx);
                if window.try_find("project-inspector").is_none() {
                    window.click("project-tools", cx);
                    window.render_frame(cx);
                }
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                for mode in [ThemeMode::Dark, ThemeMode::Light] {
                    Theme::change(mode, Some(window), cx);
                    window.render_frame(cx);
                    window.render_frame(cx);
                    let area = window.find("projects-page").bounds();
                    let places = PARTS.map(|id| (id, window.find(id).bounds()));
                    for (id, place) in places {
                        assert!(
                            place.left() >= area.left() && place.right() <= area.right() + px(1.),
                            "{width}x{height}@{scale}: {id} {place:?} in {area:?}"
                        );
                        assert!(place.size.height > px(0.), "{id} takes room");
                    }
                    if full {
                        // What can be pressed ends inside its part, too.
                        let inside = |window: &gpui_kit::Window, id: gpui_kit::ElementId| {
                            let place = window.find(id.clone()).bounds();
                            assert!(
                                place.left() >= area.left()
                                    && place.right() <= area.right() + px(1.)
                                    && place.size.width > px(0.),
                                "{width}x{height}@{scale}: {id:?} {place:?} in {area:?}"
                            );
                        };
                        for id in ["project-context", "project-board", "project-meetings"] {
                            inside(window, id.into());
                        }
                        for id in 1..=3u64 {
                            inside(window, ("project-task", id).into());
                            inside(window, ("project-task-done", id).into());
                        }
                        inside(window, ("project-meeting", 0usize).into());
                    }
                    for two in places.windows(2) {
                        let ((_, first), (id, next)) = (two[0], two[1]);
                        assert!(
                            next.top() >= first.bottom() || next.left() >= first.right(),
                            "{width}x{height}@{scale}: {id} lies over the part before it"
                        );
                    }
                }
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn a_part_shows_a_few_and_leads_to_all_of_them(cx: &mut TestAppContext) {
    let page = open(cx, 1440., 1400., vec![busy()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.asked();
    assert!(page.shows(cx, ("project-task-done", 3u64)));
    assert!(!page.shows(cx, ("project-task-done", 4u64)), "a few only");
    assert!(page.shows(cx, ("project-meeting", 2usize)));
    assert!(!page.shows(cx, ("project-meeting", 3usize)), "a few only");
    cx.update_window(page.window.into(), |_, window, _| {
        assert_eq!(
            window.find("project-meetings").label(),
            Some("See all 4 meetings")
        );
        assert_eq!(
            window.find("project-board").label(),
            Some("Open the task board. 4 still to do")
        );
    })
    .unwrap();
    page.see(cx, "project-board");
    for id in 1..=4u64 {
        assert!(page.shows(cx, ("board-card", id)), "card {id}");
    }
    page.see(cx, "project-meetings");
    for index in 0..4usize {
        assert!(page.shows(cx, ("meeting-open", index)), "meeting {index}");
    }
    page.click(cx, "project-overview");
    assert!(page.shows(cx, "project-part-meetings"));
    assert_eq!(page.asked(), [], "looking around changes nothing");
}

#[gpui_kit::test]
fn going_back_returns_to_where_the_page_was(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 620., vec![busy()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    let top = |cx: &mut TestAppContext| {
        cx.update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.find("project-part-chats").bounds().top()
        })
        .unwrap()
    };
    let first = top(cx);
    cx.update_window(page.window.into(), |_, window, cx| {
        window.scroll(
            "projects-page",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-160.))),
            cx,
        );
        window.render_frame(cx);
    })
    .unwrap();
    let scrolled = top(cx);
    assert!(scrolled < first, "the page scrolls");
    cx.update_window(page.window.into(), |_, window, cx| {
        page.shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("Open meetings", window, cx);
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    settle(cx);
    assert!(page.shows(cx, "project-meetings-panel"));
    page.click(cx, "project-overview");
    assert_eq!(top(cx), scrolled, "Back does not lose the place");
}

#[gpui_kit::test]
fn a_message_is_seen_while_the_list_is_put_away(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    if page.shows(cx, "project-inspector") {
        page.click(cx, "project-tools");
    }
    assert!(!page.shows(cx, "project-inspector"));
    page.tell(
        cx,
        ProjectEvent::Failed {
            id: Some("kitchen".into()),
            message: "The disk is full.".into(),
        },
    );
    assert!(page.shows(cx, "projects-notice"));
    page.click(cx, "projects-notice-close");
    assert!(!page.shows(cx, "projects-notice"));
}

#[gpui_kit::test]
fn a_search_is_not_carried_into_another_project(cx: &mut TestAppContext) {
    let page = open(cx, 1440., 1000., vec![kitchen(), garden()]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    page.see(cx, "project-saved-tab");
    page.type_text(cx, "project-artifact-search", "nothing is called this");
    assert!(page.shows(cx, "project-no-match"));
    page.click(cx, "project-back");
    open_card(&page, cx, "Garden");
    page.see(cx, "project-saved-tab");
    assert!(
        !page.shows(cx, "project-no-match"),
        "Garden is empty, not searched"
    );
}

#[gpui_kit::test]
fn reading_a_meeting_leaves_nothing_unfinished(cx: &mut TestAppContext) {
    let page = open(cx, 1440., 1400., vec![busy()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.asked();
    for index in [0usize, 1] {
        page.click(cx, ("project-meeting", index));
        assert!(page.shows(cx, "meeting-editor"));
        assert!(!page.shows(cx, "projects-notice"), "nothing is in the way");
        page.click(cx, "project-overview");
        assert!(!page.shows(cx, "project-meeting-draft"));
    }
    assert_eq!(page.asked(), [], "reading changes nothing");
}

#[gpui_kit::test]
fn a_menu_opens_inside_the_smallest_window_and_share_closes_again(cx: &mut TestAppContext) {
    let page = open(cx, 640., 420., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    for scale in [100, 200] {
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        for (menu, panel) in [
            ("project-add", "project-add-panel"),
            ("project-more", "project-more-actions"),
        ] {
            page.click(cx, menu);
            cx.update_window(page.window.into(), |_, window, cx| {
                window.render_frame(cx);
                let (place, room) = (window.find(panel).bounds(), window.viewport_size());
                assert!(
                    place.top() >= px(0.)
                        && place.bottom() <= room.height
                        && place.left() >= px(0.)
                        && place.right() <= room.width,
                    "{panel} {place:?} at {scale}% in {room:?}"
                );
            })
            .unwrap();
            press(&page, cx, "escape");
            assert!(!page.shows(cx, panel));
        }
    }
    let page = open(cx, 1440., 900., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-share");
    assert!(!page.shows(cx, "project-part-chats"));
    page.click(cx, "project-share");
    assert!(page.shows(cx, "project-part-chats"), "pressed again");
}
