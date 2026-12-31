//! Follow each command back through the reducer before interacting with the
//! updated card. A button accepting a click does not show where it landed.
use super::{
    InterfaceScale, Page, ProjectBook, ProjectCommand, ProjectEvent, TestAppContext, Timestamp,
    design, garden, kitchen, open, open_card, press, settle,
};
use gpui_kit::AppContext as _;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use sovra_core::projects::{BoardAction, BoardColumn};

fn show(cx: &mut TestAppContext) -> (Page, ProjectBook) {
    let project = kitchen();
    let page = open(cx, 1440., 1120., vec![project.clone(), garden()]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    page.see(cx, ("project-board", 0usize));
    assert!(page.shows(cx, "board-help"));
    page.asked();
    (page, ProjectBook::new(vec![project]))
}

/// One of the things under a card's three dots.
fn card(page: &Page, cx: &mut TestAppContext, id: u64, action: &'static str) {
    page.click(cx, ("board-more", id));
    page.click(cx, (action, id));
}

fn apply(page: &Page, cx: &mut TestAppContext, book: &mut ProjectBook, expected: BoardAction) {
    let revision = book
        .get("kitchen")
        .expect("the fixture includes Kitchen")
        .board
        .revision;
    let commands = page.asked();
    assert_eq!(
        commands,
        [ProjectCommand::Board {
            id: "kitchen".into(),
            board_id: Some("main".into()),
            revision,
            action: expected.clone()
        }]
    );
    let next = book
        .change_board("kitchen", revision, expected, Timestamp(40))
        .expect("the UI sent a valid board change");
    page.tell(cx, ProjectEvent::Changed(Box::new(next)));
}

#[gpui_kit::test]
fn create_edit_click_move_drag_archive_and_restore_a_card(cx: &mut TestAppContext) {
    let (page, mut book) = show(cx);
    page.click(cx, "board-add");
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("board-save").disabled(), Some(true));
        window.input("Pick tiles", cx);
        window.render_frame(cx);
    })
    .unwrap();
    page.type_text(cx, "board-details", "Compare colours");
    page.click(cx, "board-save");
    apply(
        &page,
        cx,
        &mut book,
        BoardAction::Add {
            title: "Pick tiles".into(),
            details: "Compare colours".into(),
            column: BoardColumn::ToDo,
        },
    );
    assert!(!page.shows(cx, "board-editor"));
    card(&page, cx, 1, "board-edit");
    cx.update_window(page.window.into(), |_, window, cx| {
        window.input(" today", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(&page, cx, "enter");
    apply(
        &page,
        cx,
        &mut book,
        BoardAction::Edit {
            id: 1,
            title: "Pick tiles today".into(),
            details: "Compare colours".into(),
        },
    );
    card(&page, cx, 1, "board-progress");
    apply(
        &page,
        cx,
        &mut book,
        BoardAction::Move {
            id: 1,
            column: BoardColumn::InProgress,
        },
    );
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let lane = window.find(("board-lane", 1usize));
        assert_eq!(lane.label(), Some("In progress (1)"));
        let title = window.find(("board-card-title", 1u64)).bounds().center();
        let done = window.find(("board-lane", 2usize)).bounds().center();
        window.drag(title, done, cx);
        window.render_frame(cx);
    })
    .unwrap();
    settle(cx);
    apply(
        &page,
        cx,
        &mut book,
        BoardAction::Move {
            id: 1,
            column: BoardColumn::Done,
        },
    );
    card(&page, cx, 1, "board-archive");
    apply(&page, cx, &mut book, BoardAction::Archive { id: 1 });
    assert!(!page.shows(cx, ("board-card", 1u64)));
    page.click(cx, "board-archived");
    page.click(cx, ("board-restore", 1u64));
    apply(&page, cx, &mut book, BoardAction::Restore { id: 1 });
    assert!(!page.shows(cx, "board-archived"));
    // It comes back to where it was: Done is the one column not offered.
    page.click(cx, ("board-more", 1u64));
    assert!(page.shows(cx, ("board-todo", 1u64)));
    assert!(!page.shows(cx, ("board-done", 1u64)));
    press(&page, cx, "escape");
    assert!(
        page.shows(cx, "project-board-panel"),
        "only the menu closes"
    );
    page.click(cx, "board-add");
    page.click(cx, "board-cancel");
    assert!(!page.shows(cx, "board-editor"));
    assert_eq!(page.asked().len(), 0);
}

#[gpui_kit::test]
fn board_drafts_survive_escape_switching_projects_and_failed_saves(cx: &mut TestAppContext) {
    let (page, mut book) = show(cx);
    page.click(cx, "board-add");
    page.type_text(cx, "board-title", "Get quotes");
    press(&page, cx, "escape");
    assert!(!page.shows(cx, "project-board-panel"));
    page.click(cx, "project-back");
    open_card(&page, cx, "Garden");
    page.see(cx, ("project-board", 0usize));
    assert!(!page.shows(cx, "board-editor"));
    page.click(cx, "project-back");
    open_card(&page, cx, "Kitchen refit");
    page.see(cx, ("project-board", 0usize));
    assert!(page.shows(cx, "board-editor"));
    page.asked();
    page.click(cx, "board-save");
    let expected = BoardAction::Add {
        title: "Get quotes".into(),
        details: String::new(),
        column: BoardColumn::ToDo,
    };
    assert_eq!(
        page.asked(),
        [ProjectCommand::Board {
            id: "kitchen".into(),
            board_id: Some("main".into()),
            revision: 0,
            action: expected.clone()
        }]
    );
    page.tell(
        cx,
        ProjectEvent::Failed {
            id: Some("kitchen".into()),
            message: "Try again.".into(),
        },
    );
    assert!(page.shows(cx, "projects-notice"));
    page.click(cx, "projects-notice-close");
    page.click(cx, "board-save");
    apply(&page, cx, &mut book, expected);
    assert!(!page.shows(cx, "board-editor"));
    assert!(page.shows(cx, ("board-card", 1u64)));
}

#[gpui_kit::test]
fn a_chat_edit_while_typing_offers_to_keep_both_cards(cx: &mut TestAppContext) {
    let (page, mut book) = show(cx);
    let add = BoardAction::Add {
        title: "Tile order".into(),
        details: String::new(),
        column: BoardColumn::ToDo,
    };
    let first = book
        .change_board("kitchen", 0, add.clone(), Timestamp(28))
        .unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(first)));
    card(&page, cx, 1, "board-edit");
    let edit = BoardAction::Edit {
        id: 1,
        title: "Tile delivery".into(),
        details: "2 pm".into(),
    };
    let newer = book
        .change_board("kitchen", 1, edit, Timestamp(32))
        .unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(newer)));
    assert!(page.shows(cx, "board-conflict"));
    page.click(cx, "board-save");
    apply(&page, cx, &mut book, add);
    assert!(page.shows(cx, ("board-card", 1u64)));
    assert!(page.shows(cx, ("board-card", 2u64)));
}

#[gpui_kit::test]
fn board_columns_and_controls_fit_at_both_extremes_in_both_themes(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let mut book = ProjectBook::new(vec![kitchen()]);
        let project = book
            .change_board(
                "kitchen",
                0,
                BoardAction::Add {
                    title: "a".repeat(120),
                    details: "Example details".into(),
                    column: BoardColumn::ToDo,
                },
                Timestamp(14),
            )
            .unwrap();
        let page = open(cx, width, height, vec![project]);
        page.go(cx);
        cx.update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.scroll(
                "projects-page",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(-200.),
                )),
                cx,
            );
            window.render_frame(cx);
            window.click(("project-card", 0usize), cx);
            window.render_frame(cx);
            if window.try_find("project-inspector").is_none() {
                window.click("project-tools", cx);
                window.render_frame(cx);
            }
            window.render_frame(cx);
            window.click(("project-board", 0usize), cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(page.window.into(), |_, window, cx| {
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, Some(window), cx);
                window.render_frame(cx);
                let area = window.find("projects-page").bounds();
                for id in ["board-tick", "board-more", "board-card"] {
                    let item = window.find((id, 1u64)).bounds();
                    assert!(
                        item.left() >= area.left() && item.right() <= area.right(),
                        "{id} {item:?} at {scale} in {area:?}"
                    );
                }
                let lanes = [0usize, 1, 2].map(|i| window.find(("board-lane", i)).bounds());
                for lane in lanes {
                    assert!(
                        lane.left() >= area.left() && lane.right() <= area.right(),
                        "{lane:?} at {scale} in {area:?}"
                    );
                }
                if width >= 2560. {
                    assert_eq!(lanes[0].top(), lanes[1].top());
                    assert_eq!(lanes[0].top(), lanes[2].top());
                    assert!(
                        lanes[0].right() <= lanes[1].left() && lanes[1].right() <= lanes[2].left()
                    );
                }
            }
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn reminders_reject_invalid_times_and_can_be_removed_without_moving_a_card(
    cx: &mut TestAppContext,
) {
    let (page, mut book) = show(cx);
    page.click(cx, "board-add");
    page.type_text(cx, "board-title", "Order samples");
    page.type_text(cx, "board-reminder", "25:70");
    page.click(cx, "board-save");
    assert!(page.shows(cx, "projects-notice"));
    assert_eq!(page.asked().len(), 0);
    page.click(cx, "projects-notice-close");
    page.click(cx, "board-reminder-clear");
    page.type_text(cx, "board-reminder", "2099-09-20 14:30");
    page.click(cx, "board-save");
    let task = |id, column, reminder| BoardAction::SetTask {
        id,
        title: "Order samples".into(),
        details: String::new(),
        column,
        reminder,
    };
    let at = sovra_core::LocalTime::try_from("2099-09-20T14:30".to_owned()).unwrap();
    apply(
        &page,
        cx,
        &mut book,
        task(None, BoardColumn::ToDo, Some(at)),
    );
    assert!(page.shows(cx, ("board-reminder-at", 1u64)));
    card(&page, cx, 1, "board-progress");
    apply(
        &page,
        cx,
        &mut book,
        BoardAction::Move {
            id: 1,
            column: BoardColumn::InProgress,
        },
    );
    card(&page, cx, 1, "board-edit");
    page.click(cx, "board-reminder-clear");
    page.click(cx, "board-save");
    apply(
        &page,
        cx,
        &mut book,
        task(Some(1), BoardColumn::InProgress, None),
    );
    assert!(!page.shows(cx, ("board-reminder-at", 1u64)));
    page.click(cx, ("board-more", 1u64));
    assert!(page.shows(cx, ("board-todo", 1u64)));
}

#[gpui_kit::test]
fn a_tick_that_is_taken_back_puts_the_task_where_it_was(cx: &mut TestAppContext) {
    let mut book = ProjectBook::new(vec![kitchen()]);
    let project = book
        .change_board(
            "kitchen",
            0,
            BoardAction::Add {
                title: "Pick tiles".into(),
                details: String::new(),
                column: BoardColumn::InProgress,
            },
            Timestamp(14),
        )
        .unwrap();
    let page = open(cx, 1440., 1120., vec![project, garden()]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    let left = |cx: &mut TestAppContext| {
        cx.update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            let board = window.find(("project-board", 0usize));
            board.label().unwrap_or_default().to_owned()
        })
        .unwrap()
    };
    assert_eq!(left(cx), "Open the board Main board · 1 task left");
    page.see(cx, ("project-board", 0usize));
    page.asked();
    page.click(cx, ("board-tick", 1u64));
    let to = |column| BoardAction::Move { id: 1, column };
    apply(&page, cx, &mut book, to(BoardColumn::Done));
    // The second press of a double-click does not undo the first.
    page.click(cx, ("board-tick", 1u64));
    assert_eq!(page.asked(), []);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    page.click(cx, ("board-tick", 1u64));
    apply(&page, cx, &mut book, to(BoardColumn::InProgress));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    page.click(cx, ("board-tick", 1u64));
    apply(&page, cx, &mut book, to(BoardColumn::Done));
    page.click(cx, "project-overview");
    assert_eq!(left(cx), "Open the board Main board · All done");
}

#[gpui_kit::test]
fn reading_a_task_leaves_nothing_unfinished_and_a_changed_one_is_kept(cx: &mut TestAppContext) {
    let mut book = ProjectBook::new(vec![kitchen()]);
    for (revision, title) in ["Pick tiles", "Order taps"].into_iter().enumerate() {
        book.change_board(
            "kitchen",
            revision as u64,
            BoardAction::Add {
                title: title.into(),
                details: String::new(),
                column: BoardColumn::ToDo,
            },
            Timestamp(14),
        )
        .unwrap();
    }
    let project = book.get("kitchen").unwrap().clone();
    let page = open(cx, 1440., 1120., vec![project]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    let title = |cx: &mut TestAppContext| {
        cx.update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.find("board-title").value().map(str::to_owned)
        })
        .unwrap()
    };
    let task = |cx: &mut TestAppContext, id: u64| {
        page.see(cx, ("project-board", 0usize));
        if page.shows(cx, ("board-card-title", id)) {
            page.click(cx, ("board-card-title", id));
        }
    };
    task(cx, 1);
    assert!(page.shows(cx, "board-editor"));
    page.click(cx, "project-overview");
    assert!(
        !page.shows(cx, "project-task-draft"),
        "it was only looked at"
    );
    task(cx, 2);
    assert!(!page.shows(cx, "projects-notice"), "nothing is in the way");
    assert_eq!(title(cx).as_deref(), Some("Order taps"));

    // Words that are not saved stay, and say so when another task is opened.
    page.type_text(cx, "board-title", " today");
    press(&page, cx, "escape");
    assert!(page.shows(cx, "project-task-draft"));
    page.click(cx, "project-task-draft");
    assert!(!page.shows(cx, "projects-notice"), "it is the same task");
    assert_eq!(title(cx).as_deref(), Some("Order taps today"));
    page.asked();
    page.click(cx, "board-cancel");
    page.click(cx, "project-overview");
    assert!(!page.shows(cx, "project-task-draft"));
    assert_eq!(page.asked(), [], "nothing was changed");
}

/// The project with a second board, made as a person makes it.
fn second_board(page: &Page, cx: &mut TestAppContext, book: &mut ProjectBook) -> String {
    new_board(page, cx, book, "Design")
}

fn new_board(page: &Page, cx: &mut TestAppContext, book: &mut ProjectBook, called: &str) -> String {
    page.click(cx, "board-new");
    page.type_text(cx, "board-name", called);
    page.click(cx, ("board-colour", 3usize));
    page.click(cx, "board-form-save");
    let asked = page.asked();
    let [
        ProjectCommand::CreateBoard {
            id,
            board_id,
            name,
            color_index: 3,
        },
    ] = asked.as_slice()
    else {
        panic!("expected a new board, got {asked:?}");
    };
    assert_eq!((id.as_str(), name.as_str()), ("kitchen", called));
    let next = book
        .create_board(id, board_id, name, 3, Timestamp(50))
        .expect("the board is a new one");
    page.tell(cx, ProjectEvent::Changed(Box::new(next)));
    board_id.clone()
}

/// Does on the second board what the page asked for.
fn apply_on(
    page: &Page,
    cx: &mut TestAppContext,
    book: &mut ProjectBook,
    board: &str,
    expected: BoardAction,
) {
    let revision = book
        .get("kitchen")
        .and_then(|project| project.board_by_id(board))
        .expect("the board is there")
        .revision;
    assert_eq!(
        page.asked(),
        [ProjectCommand::Board {
            id: "kitchen".into(),
            board_id: Some(board.into()),
            revision,
            action: expected.clone()
        }]
    );
    let next = book
        .change_board_in("kitchen", Some(board), revision, expected, Timestamp(51))
        .expect("the UI sent a valid board change");
    page.tell(cx, ProjectEvent::Changed(Box::new(next)));
}

fn sketch(column: BoardColumn) -> BoardAction {
    BoardAction::Add {
        title: "Sketch layout".into(),
        details: String::new(),
        column,
    }
}

#[gpui_kit::test]
fn tasks_can_be_kept_on_several_boards(cx: &mut TestAppContext) {
    let (page, mut book) = show(cx);
    // It looks the same with one board as with more. The last one can't go.
    assert!(page.shows(cx, ("board-tab", 0usize)));
    page.click(cx, "board-choices");
    assert!(page.shows(cx, "board-rename"));
    assert!(!page.shows(cx, "board-delete"));
    press(&page, cx, "escape");
    page.click(cx, "board-new");
    press(&page, cx, "escape");
    assert!(!page.shows(cx, "board-form"));
    assert!(
        page.shows(cx, "project-board-panel"),
        "only the form closes"
    );

    let design = second_board(&page, cx, &mut book);
    // The new one is open, and a task goes right into a column of it.
    page.click(cx, ("board-lane-add", 1usize));
    page.type_text(cx, "board-title", "Sketch layout");
    page.click(cx, "board-save");
    apply_on(
        &page,
        cx,
        &mut book,
        &design,
        sketch(BoardColumn::InProgress),
    );
    assert!(page.shows(cx, ("board-card", 1u64)));

    // The project's page lists every board, and each opens its own tasks.
    page.click(cx, "project-overview");
    page.click(cx, ("project-board", 0usize));
    assert!(!page.shows(cx, ("board-card", 1u64)));
    page.click(cx, "project-overview");
    page.click(cx, ("project-board", 1usize));
    page.click(cx, ("board-tick", 1u64));
    let done = BoardAction::Move {
        id: 1,
        column: BoardColumn::Done,
    };
    apply_on(&page, cx, &mut book, &design, done);
    page.click(cx, ("board-card-title", 1u64));
    assert!(page.shows(cx, "board-editor"));
    page.click(cx, "board-cancel");
    assert!(page.shows(cx, ("board-card", 1u64)));

    // To the other board, with its number and its column.
    page.click(cx, ("board-more", 1u64));
    page.click(cx, ("board-card-to", 0usize));
    let revision = book
        .get("kitchen")
        .and_then(|project| project.board_by_id(&design))
        .expect("the board is there")
        .revision;
    assert_eq!(
        page.asked(),
        [ProjectCommand::MoveCardToBoard {
            id: "kitchen".into(),
            from_board: design.clone(),
            revision,
            card_id: 1,
            to_board: "main".into(),
            column: BoardColumn::Done,
        }]
    );
    let next = book
        .move_card_to_board(
            "kitchen",
            &design,
            revision,
            1,
            "main",
            BoardColumn::Done,
            Timestamp(52),
        )
        .expect("the card can move");
    page.tell(cx, ProjectEvent::Changed(Box::new(next)));
    assert!(!page.shows(cx, ("board-card", 1u64)));
    page.click(cx, ("board-tab", 0usize));
    assert!(page.shows(cx, ("board-card", 1u64)));

    // A board is deleted by a second press.
    page.click(cx, ("board-tab", 1usize));
    page.click(cx, "board-choices");
    page.click(cx, "board-delete");
    assert_eq!(page.asked(), []);
    page.click(cx, "board-delete");
    assert_eq!(
        page.asked(),
        [ProjectCommand::DeleteBoard {
            id: "kitchen".into(),
            board_id: design.clone(),
        }]
    );
    let next = book
        .delete_board("kitchen", &design, Timestamp(54))
        .expect("another board is left");
    page.tell(cx, ProjectEvent::Changed(Box::new(next)));
    assert!(!page.shows(cx, ("board-tab", 1usize)));
    assert!(page.shows(cx, ("board-card", 1u64)));
}

#[gpui_kit::test]
fn a_new_board_from_the_page_leads_back_to_it(cx: &mut TestAppContext) {
    let (page, mut book) = show(cx);
    page.click(cx, "project-overview");
    for leave in ["board-form-cancel", "board-form-back"] {
        page.click(cx, "project-new-board");
        page.click(cx, leave);
        assert!(page.shows(cx, "project-part-boards"), "{leave}");
    }
    page.click(cx, "project-add");
    page.click(cx, "project-add-board");
    press(&page, cx, "escape");
    assert!(page.shows(cx, "project-part-boards"));
    // From an open board it leads back to that one.
    page.click(cx, ("project-board", 0usize));
    page.click(cx, "board-new");
    page.click(cx, "board-form-cancel");
    assert!(page.shows(cx, "project-board-panel"));
    // Once it is made, it is open.
    second_board(&page, cx, &mut book);
    assert!(page.shows(cx, "project-board-panel"));
    page.click(cx, "project-overview");
    assert!(page.shows(cx, ("project-board", 1usize)));
}

#[gpui_kit::test]
fn a_new_task_goes_on_the_board_that_is_chosen_for_it(cx: &mut TestAppContext) {
    let (page, mut book) = show(cx);
    page.click(cx, "board-add");
    assert!(
        !page.shows(cx, "board-editor-boards"),
        "there is only one board"
    );
    page.click(cx, "board-cancel");
    let design = second_board(&page, cx, &mut book);
    page.click(cx, "project-overview");
    page.click(cx, ("project-board", 0usize));
    page.click(cx, "board-add");
    page.type_text(cx, "board-title", "Sketch layout");
    page.click(cx, ("board-editor-board", 1usize));
    assert!(page.shows(cx, "board-editor"), "the words stay");
    page.click(cx, "board-save");
    apply_on(&page, cx, &mut book, &design, sketch(BoardColumn::ToDo));
    assert!(page.shows(cx, ("board-card", 1u64)), "that board is open");
    // A task that is there already is moved with its own menu.
    page.click(cx, ("board-card-title", 1u64));
    assert!(!page.shows(cx, "board-editor-boards"));
}

/// Regression: a second new board had the ID of the first one and was always refused.
#[gpui_kit::test]
fn a_project_can_have_as_many_boards_as_it_may(cx: &mut TestAppContext) {
    let (page, mut book) = show(cx);
    let mut made = std::collections::BTreeSet::new();
    for number in 1..sovra_core::projects::MAX_BOARDS {
        assert!(made.insert(new_board(&page, cx, &mut book, &format!("Board {number}"))));
    }
    // The button says why there can be no more.
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("board-new")
                .label()
                .is_some_and(|label| label.contains("up to 20"))
        );
    })
    .unwrap();
    page.click(cx, "board-new");
    assert!(!page.shows(cx, "board-form"));
}

#[gpui_kit::test]
fn a_board_name_that_is_taken_stays_to_be_changed(cx: &mut TestAppContext) {
    let (page, mut book) = show(cx);
    let design = second_board(&page, cx, &mut book);
    page.click(cx, "board-choices");
    page.click(cx, "board-rename");
    page.type_text(cx, "board-name", " work");
    page.click(cx, "board-form-save");
    let rename = |name: &str| ProjectCommand::RenameBoard {
        id: "kitchen".into(),
        board_id: design.clone(),
        name: name.into(),
        color_index: 3,
    };
    assert_eq!(page.asked(), [rename("Design work")]);
    page.tell(
        cx,
        ProjectEvent::Failed {
            id: Some("kitchen".into()),
            message: "A board named “Design work” already exists.".into(),
        },
    );
    assert!(page.shows(cx, "projects-notice"));
    page.type_text(cx, "board-name", " two");
    page.click(cx, "board-form-save");
    assert!(
        !page.shows(cx, "projects-notice"),
        "the message was about the other name"
    );
    assert_eq!(page.asked(), [rename("Design work two")]);
    let next = book
        .rename_board("kitchen", &design, "Design work two", 3, Timestamp(60))
        .expect("the name is free");
    page.tell(cx, ProjectEvent::Changed(Box::new(next)));
    assert!(!page.shows(cx, "board-form"));
    assert!(page.shows(cx, "board-switcher"));

    // A message about a name goes with the form, too.
    page.click(cx, "board-new");
    page.type_text(cx, "board-name", &"w".repeat(70));
    page.click(cx, "board-form-save");
    assert!(page.shows(cx, "projects-notice"));
    page.click(cx, "board-form-cancel");
    assert!(!page.shows(cx, "projects-notice"));

    // Escape does the same from the page and from the chat beside it.
    for from in ["board-name", "chat-composer-input"] {
        page.click(cx, "board-new");
        page.type_text(cx, "board-name", &"w".repeat(70));
        page.click(cx, "board-form-save");
        assert!(page.shows(cx, "projects-notice"), "{from}");
        page.click(cx, from);
        press(&page, cx, "escape");
        assert!(!page.shows(cx, "board-form"), "{from}");
        assert!(!page.shows(cx, "projects-notice"), "{from}");
    }
}

#[gpui_kit::test]
fn words_of_a_task_outlive_its_board(cx: &mut TestAppContext) {
    let (page, mut book) = show(cx);
    let design = second_board(&page, cx, &mut book);
    page.click(cx, "board-add");
    page.type_text(cx, "board-title", "Sketch layout");
    // On another board a line leads back to what is being written.
    page.click(cx, ("board-tab", 0usize));
    assert!(!page.shows(cx, "board-editor"));
    page.click(cx, "board-draft");
    assert!(page.shows(cx, "board-editor"));
    // The board goes, for example from a phone. The words do not.
    let next = book
        .delete_board("kitchen", &design, Timestamp(70))
        .expect("another board is left");
    page.tell(cx, ProjectEvent::Changed(Box::new(next)));
    assert!(page.shows(cx, "board-editor"));
    page.click(cx, "board-save");
    apply(&page, cx, &mut book, sketch(BoardColumn::ToDo));
    assert!(page.shows(cx, ("board-card", 1u64)));
}

#[gpui_kit::test]
fn what_was_said_about_a_task_goes_when_the_person_leaves_it(cx: &mut TestAppContext) {
    let (page, mut book) = show(cx);
    second_board(&page, cx, &mut book);
    page.click(cx, "board-add");
    page.type_text(cx, "board-title", &"w".repeat(121));
    let refused = |cx: &mut TestAppContext| {
        page.click(cx, "board-save");
        assert!(page.shows(cx, "projects-notice"));
        assert_eq!(page.asked(), []);
    };
    refused(cx);
    page.click(cx, ("board-tab", 0usize));
    assert!(!page.shows(cx, "projects-notice"));
    page.click(cx, "board-draft");
    refused(cx);
    press(&page, cx, "escape");
    assert!(!page.shows(cx, "projects-notice"));

    // A message about something else stays until it was read.
    page.tell(
        cx,
        ProjectEvent::Failed {
            id: Some("kitchen".into()),
            message: "The disk is full.".into(),
        },
    );
    page.see(cx, ("project-board", 0usize));
    press(&page, cx, "escape");
    assert!(page.shows(cx, "projects-notice"));
}

#[gpui_kit::test]
fn boards_fit_in_a_small_window_with_large_words(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let mut book = ProjectBook::new(vec![kitchen()]);
        for index in 1..6u8 {
            book.create_board(
                "kitchen",
                &format!("b{index}"),
                &format!("{index}{}", "w".repeat(59)),
                index,
                Timestamp(20),
            )
            .expect("the name is free");
        }
        let project = book.get("kitchen").expect("it is there").clone();
        let page = open(cx, width, height, vec![project]);
        page.go(cx);
        open_card(&page, cx, "Kitchen refit");
        // In a small window the project's list opens over the chat.
        if !page.shows(cx, "project-inspector") {
            page.click(cx, "project-tools");
        }
        page.click(cx, ("project-board", 0usize));
        cx.update_window(page.window.into(), |_, window, cx| {
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, Some(window), cx);
                window.render_frame(cx);
                let area = window.find("projects-page").bounds();
                for index in 0..6usize {
                    let tab = window.find(("board-tab", index)).bounds();
                    assert!(
                        tab.left() >= area.left() && tab.right() <= area.right(),
                        "{index} {tab:?} at {scale} in {area:?}"
                    );
                }
            }
        })
        .unwrap();
    }
}

/// Somebody who never had a board reads what it is, until there is a task on it.
#[gpui_kit::test]
fn an_empty_project_says_what_a_board_is(cx: &mut TestAppContext) {
    let (page, mut book) = show(cx);
    page.click(cx, "project-overview");
    assert!(page.shows(cx, "project-boards-first"));
    let revision = book.get("kitchen").unwrap().board.revision;
    let changed = book
        .change_board("kitchen", revision, sketch(BoardColumn::ToDo), Timestamp(9))
        .unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(changed)));
    assert!(!page.shows(cx, "project-boards-first"));
}

/// **Share** is a side step: going back leads to what was open.
#[gpui_kit::test]
fn going_back_from_share_leads_to_the_board(cx: &mut TestAppContext) {
    let (page, _) = show(cx);
    for back in ["escape", "again"] {
        page.click(cx, "project-share");
        assert!(page.shows(cx, "project-share-groups") && !page.shows(cx, "board-help"));
        if back == "escape" {
            press(&page, cx, "escape");
        } else {
            page.click(cx, "project-share");
        }
        assert!(page.shows(cx, "board-help"), "{back}");
    }
    page.click(cx, "project-overview");
    page.click(cx, "project-share");
    press(&page, cx, "escape");
    assert!(page.shows(cx, "project-part-boards"));
}
