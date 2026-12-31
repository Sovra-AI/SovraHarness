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
                board_id: None,
            },
            Timestamp(30 + index),
        )
        .expect("the meeting is saved");
    }
    book.get("kitchen").expect("the project exists").clone()
}

const PARTS: [&str; 5] = [
    "project-part-boards",
    "project-part-chats",
    "project-part-files",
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
                        for id in ["project-context", "project-new-board", "project-meetings"] {
                            inside(window, id.into());
                        }
                        inside(window, ("project-board", 0usize).into());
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
    assert!(page.shows(cx, ("project-meeting", 2usize)));
    assert!(!page.shows(cx, ("project-meeting", 3usize)), "a few only");
    cx.update_window(page.window.into(), |_, window, _| {
        assert_eq!(
            window.find("project-meetings").label(),
            Some("See all 4 meetings")
        );
        assert_eq!(
            window.find(("project-board", 0usize)).label(),
            Some("Open the board Main board · 4 tasks left")
        );
    })
    .unwrap();
    page.see(cx, ("project-board", 0usize));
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

/// A chat, a file, a meeting and a board take one line each, and the same one.
#[gpui_kit::test]
fn everything_on_the_page_takes_one_line(cx: &mut TestAppContext) {
    let mut project = busy();
    project.chats = vec!["tiles".into()];
    let page = open(cx, 1440., 1400., vec![project]);
    with_a_chat(&page, cx);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let high = |id: gpui_kit::ElementId| window.find(id).bounds().size.height;
        let board = high(("project-board", 0usize).into());
        assert!(board <= px(40.), "{board:?}");
        for id in ["project-chat", "project-meeting"] {
            assert_eq!(high((id, 0usize).into()), board, "{id}");
        }
        assert_eq!(high("project-new-board".into()), board);
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_project_with_many_boards_shows_the_busy_ones_first(cx: &mut TestAppContext) {
    let mut book = ProjectBook::new(vec![kitchen()]);
    for number in 1..sovra_core::projects::MAX_BOARDS {
        book.create_board(
            "kitchen",
            &format!("b{number}"),
            &format!("Board {number}"),
            0,
            Timestamp(20),
        )
        .expect("the name is free");
    }
    let add = BoardAction::Add {
        title: "Hang the lamps".into(),
        details: String::new(),
        column: BoardColumn::InProgress,
    };
    let project = book
        .change_board_in("kitchen", Some("b19"), 0, add, Timestamp(21))
        .expect("the task is added");
    let page = open(cx, 1440., 1400., vec![project]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.asked();
    assert!(
        page.shows(cx, ("project-board", 19usize)),
        "it has a task left"
    );
    assert!(!page.shows(cx, ("project-board", 10usize)));
    page.click(cx, "project-all-boards");
    for index in 0..20usize {
        assert!(page.shows(cx, ("project-board", index)), "board {index}");
    }
    page.click(cx, "project-all-boards");
    assert!(!page.shows(cx, ("project-board", 10usize)));
    // There can be no more, and it says so.
    page.click(cx, "project-new-board");
    assert!(!page.shows(cx, "board-form"));
    page.click(cx, ("project-board", 19usize));
    assert!(page.shows(cx, ("board-card", 1u64)));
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

/// Every item of a menu can be pressed by a phone or an assistant too. A menu
/// paints outside what its button stands in, and must not count as cut off.
#[gpui_kit::test]
fn a_menu_says_that_it_paints_outside_the_page(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![busy()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    let open_popup = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(id).expanded(), Some(true), "{id}");
        })
        .expect("headless window is available");
    };
    // Escape gives the keyboard back to the button, so that Enter opens it again.
    for button in ["project-add", "project-more"] {
        page.click(cx, button);
        open_popup(cx, "project-menu-popup");
        press(&page, cx, "escape");
        assert!(!page.shows(cx, "project-menu-popup"));
        press(&page, cx, "enter");
        open_popup(cx, "project-menu-popup");
        press(&page, cx, "escape");
    }
    page.see(cx, ("project-board", 0usize));
    page.click(cx, ("board-more", 1u64));
    open_popup(cx, "board-menu-popup");
    press(&page, cx, "escape");
    assert!(!page.shows(cx, "board-menu-popup"));
    press(&page, cx, "enter");
    open_popup(cx, "board-menu-popup");
    press(&page, cx, "escape");

    // One menu after the other: Enter opens the one that was closed last.
    page.click(cx, "project-more");
    press(&page, cx, "escape");
    page.click(cx, ("board-more", 1u64));
    press(&page, cx, "escape");
    press(&page, cx, "enter");
    open_popup(cx, "board-menu-popup");
    assert!(!page.shows(cx, "project-menu-popup"));
    press(&page, cx, "escape");
    page.click(cx, "board-choices");
    press(&page, cx, "escape");
    press(&page, cx, "enter");
    open_popup(cx, "board-choices-popup");
}

#[gpui_kit::test]
fn instructions_that_are_not_saved_are_on_the_page_of_their_project(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen(), garden()]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    page.pick(cx, "project-more", "project-about");
    press(&page, cx, "escape");
    assert!(
        !page.shows(cx, "project-about-draft"),
        "nothing was written, so nothing waits"
    );
    page.pick(cx, "project-more", "project-about");
    page.type_text(cx, "project-about-text", "Prices with tax");
    press(&page, cx, "escape");
    assert!(page.shows(cx, "project-about-draft"));

    page.click(cx, "project-back");
    open_card(&page, cx, "Garden");
    assert!(!page.shows(cx, "project-about-draft"));
    page.pick(cx, "project-more", "project-about");
    page.type_text(cx, "project-about-text", "Only native plants");
    press(&page, cx, "escape");
    page.click(cx, "project-back");
    open_card(&page, cx, "Kitchen refit");
    page.click(cx, "project-about-draft");
    page.asked();
    page.click(cx, "project-about-save");
    let asked = page.asked();
    assert!(
        matches!(asked.as_slice(), [ProjectCommand::SetAbout { id, about }]
            if id == "kitchen" && about == "Prices with tax"),
        "{asked:?}"
    );
    assert!(!page.shows(cx, "project-about-draft"));
}

#[gpui_kit::test]
fn a_projects_line_says_only_what_is_in_it(cx: &mut TestAppContext) {
    let mut book = ProjectBook::new(vec![garden()]);
    let visited = book
        .save_meeting(
            "garden",
            MeetingDraft {
                id: "visit".into(),
                title: "Site visit".into(),
                revision: 0,
                notes: "Measure the beds".into(),
                add_actions: false,
                board_id: None,
            },
            Timestamp(30),
        )
        .expect("the meeting is saved");
    let mut empty = garden();
    empty.id = "shed".into();
    empty.name = "Shed".into();
    let page = open(cx, 1280., 820., vec![visited, empty]);
    page.go(cx);
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let lines: Vec<_> = (0..2usize)
            .map(|index| {
                let line = window.find(("project-card-details", index));
                line.label().unwrap_or_default().to_owned()
            })
            .collect();
        assert!(
            lines.iter().any(|line| line.starts_with("1 meeting · ")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("Nothing in it yet · ")),
            "{lines:?}"
        );
    })
    .expect("headless window is available");
}

#[gpui_kit::test]
fn a_chat_keeps_its_name_when_the_new_one_is_empty(cx: &mut TestAppContext) {
    let mut project = kitchen();
    project.chats = vec!["tiles".into()];
    let page = open(cx, 1280., 820., vec![project]);
    let mut thread = sovra_core::chat_history::ChatThread::new("tiles", Timestamp(1));
    thread.title = "Tiles".into();
    thread.last_message_preview = "Which tiles?".into();
    thread.messages = vec![sovra_core::ChatMessage::user("ask", "Which tiles?", "")];
    page.events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![thread],
        })
        .expect("headless test fixture is available");
    settle(cx);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.see(cx, "project-history");
    let rename = |cx: &mut TestAppContext, name: &str| {
        cx.update_window(page.window.into(), |_, window, cx| {
            page.shell.update(cx, |shell, cx| {
                shell.begin_rename_thread("tiles", window, cx);
            });
            window.render_frame(cx);
            window.click("project-rename-chat-input", cx);
            window.render_frame(cx);
        })
        .expect("headless window is available");
        settle(cx);
        press(&page, cx, "ctrl-a");
        press(&page, cx, "backspace");
        cx.update_window(page.window.into(), |_, window, cx| {
            window.input(name, cx);
            window.render_frame(cx);
        })
        .expect("headless window is available");
        settle(cx);
    };
    let title = |cx: &mut TestAppContext| {
        page.shell.read_with(cx, |shell, _| {
            let threads = &shell.workspace().threads;
            threads
                .iter()
                .find(|t| t.id == "tiles")
                .map(|t| t.title.clone())
        })
    };
    rename(cx, "");
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let save = window.find("project-rename-chat-save");
        assert_eq!(save.disabled(), Some(true));
    })
    .expect("headless window is available");
    press(&page, cx, "enter");
    assert_eq!(title(cx).as_deref(), Some("Tiles"));
    assert!(page.shows(cx, "project-rename-chat-save"));
    // Escape ends the renaming, and only that.
    press(&page, cx, "escape");
    assert!(!page.shows(cx, "project-rename-chat-save"));
    assert!(page.shows(cx, ("project-chat", 0usize)));
    rename(cx, "Wall tiles");
    press(&page, cx, "enter");
    assert_eq!(title(cx).as_deref(), Some("Wall tiles"));
}

/// One chat with a question in it. It is in a project only if the project lists it.
fn with_a_chat(page: &Page, cx: &mut TestAppContext) {
    let mut thread = sovra_core::chat_history::ChatThread::new("tiles", Timestamp(1));
    thread.title = "Tiles".into();
    thread.last_message_preview = "Which tiles?".into();
    thread.messages = vec![sovra_core::ChatMessage::user("ask", "Which tiles?", "")];
    page.events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![thread],
        })
        .expect("headless test fixture is available");
    settle(cx);
}

/// Asks for a project for the chat, from the sidebar.
fn file_the_chat(page: &Page, cx: &mut TestAppContext) {
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        click_in_sidebar(window, ("chat-thread-row", 0usize), cx);
        window.render_frame(cx);
        click_in_sidebar(window, ("chat-thread-project-move", 0usize), cx);
        window.render_frame(cx);
    })
    .expect("headless window is available");
    settle(cx);
    assert!(page.shows(cx, "project-filing-cancel"));
}

#[gpui_kit::test]
fn a_chat_that_is_not_moved_is_what_the_person_returns_to(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    with_a_chat(&page, cx);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    let chat_is_open = |cx: &mut TestAppContext| {
        page.shell.read_with(cx, |shell, _| {
            let state = shell.workspace();
            state.session_id == "tiles" && state.active_tab == NavTab::Chat
        })
    };
    file_the_chat(&page, cx);
    page.click(cx, "project-filing-cancel");
    assert!(chat_is_open(cx), "Cancel leads back to the chat");
    file_the_chat(&page, cx);
    press(&page, cx, "escape");
    assert!(chat_is_open(cx), "so does Escape");
}

#[gpui_kit::test]
fn a_chat_that_was_moved_is_open_in_its_project(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    with_a_chat(&page, cx);
    file_the_chat(&page, cx);
    page.asked();
    page.click(cx, ("project-card", 0usize));
    let asked = page.asked();
    assert!(
        matches!(asked.first(), Some(ProjectCommand::AddChat { id, session_id })
            if id == "kitchen" && session_id == "tiles"),
        "{asked:?}"
    );
    let mut project = kitchen();
    project.chats = vec!["tiles".into()];
    project.revision += 1;
    page.tell(cx, ProjectEvent::Changed(Box::new(project)));
    page.shell.read_with(cx, |shell, _| {
        let state = shell.workspace();
        assert_eq!(state.session_id, "tiles");
        assert_eq!(state.active_tab, NavTab::Projects);
    });
}

#[gpui_kit::test]
fn a_helper_opens_where_it_was_pressed(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 1600., vec![kitchen()]);
    page.events
        .send_blocking(Event::Teams(sovra_core::teams::TeamEvent::Loaded {
            members: sovra_core::teams::default_team(),
        }))
        .expect("headless test fixture is available");
    settle(cx);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.pick(cx, "project-more", "project-agents");
    let places = |cx: &mut TestAppContext| {
        cx.update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            let card = window.find(("team-member-line", 2usize)).bounds();
            (
                card,
                window.try_find("team-member-open").map(|it| it.bounds()),
            )
        })
        .expect("headless window is available")
    };
    let (before, _) = places(cx);
    page.click(cx, ("team-member-line", 2usize));
    let (card, details) = places(cx);
    let details = details.expect("its details are open");
    assert_eq!(card, before, "the pressed card stays under the finger");
    assert!(details.top() >= card.bottom());
}
