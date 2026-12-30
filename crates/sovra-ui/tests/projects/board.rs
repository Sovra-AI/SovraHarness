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
    page.click(cx, "project-board");
    assert!(page.shows(cx, "board-help"));
    page.asked();
    (page, ProjectBook::new(vec![project]))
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
    page.click(cx, ("board-edit", 1u64));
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
    page.click(cx, ("board-progress", 1u64));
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
    page.click(cx, ("board-archive", 1u64));
    apply(&page, cx, &mut book, BoardAction::Archive { id: 1 });
    assert!(!page.shows(cx, ("board-card", 1u64)));
    page.click(cx, "board-archived");
    page.click(cx, ("board-restore", 1u64));
    apply(&page, cx, &mut book, BoardAction::Restore { id: 1 });
    assert!(!page.shows(cx, "board-archived"));
    assert!(page.shows(cx, ("board-todo", 1u64)));
    assert!(!page.shows(cx, ("board-done", 1u64)));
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
    page.click(cx, "project-board");
    assert!(!page.shows(cx, "board-editor"));
    page.click(cx, "project-back");
    open_card(&page, cx, "Kitchen refit");
    page.click(cx, "project-board");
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
    page.click(cx, ("board-edit", 1u64));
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
            window.click("project-board", cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(page.window.into(), |_, window, cx| {
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, Some(window), cx);
                window.render_frame(cx);
                let area = window.find("projects-page").bounds();
                for id in [
                    "board-progress",
                    "board-done",
                    "board-archive",
                    "board-edit",
                    "board-card",
                ] {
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
    page.click(cx, ("board-progress", 1u64));
    apply(
        &page,
        cx,
        &mut book,
        BoardAction::Move {
            id: 1,
            column: BoardColumn::InProgress,
        },
    );
    page.click(cx, ("board-edit", 1u64));
    page.click(cx, "board-reminder-clear");
    page.click(cx, "board-save");
    apply(
        &page,
        cx,
        &mut book,
        task(Some(1), BoardColumn::InProgress, None),
    );
    assert!(!page.shows(cx, ("board-reminder-at", 1u64)));
    assert!(page.shows(cx, ("board-todo", 1u64)));
}

#[gpui_kit::test]
fn create_switch_rename_move_cards_and_delete_multiple_boards(cx: &mut TestAppContext) {
    let (page, mut book) = show(cx);
    // Only one board initially -> Delete is hidden.
    assert!(!page.shows(cx, "board-delete"));
    // Create a second board via board form and Escape check.
    page.click(cx, "board-new");
    assert!(page.shows(cx, "board-form"));
    press(&page, cx, "escape");
    assert!(!page.shows(cx, "board-form"));
    assert!(page.shows(cx, "project-board-panel"));

    page.click(cx, "board-new");
    page.type_text(cx, "board-name-input", "Design");
    page.click(cx, ("board-color", 1usize));
    page.click(cx, "board-form-save");
    let cmds = page.asked();
    assert_eq!(cmds.len(), 1);
    let ProjectCommand::CreateBoard {
        id,
        board_id,
        name,
        color_index,
    } = &cmds[0]
    else {
        panic!("expected CreateBoard, got {cmds:?}");
    };
    assert_eq!(name, "Design");
    assert_eq!(*color_index, 1);
    let design_id = board_id.clone();
    let updated = book
        .create_board(id, &design_id, name, *color_index, Timestamp(50))
        .unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(updated)));
    assert!(page.shows(cx, ("board-tab", 1usize)));
    assert!(page.shows(cx, "board-delete"));

    // Quick-add a card right into the In progress lane of Design.
    page.click(cx, ("board-lane-add", 1usize));
    assert!(page.shows(cx, "board-editor"));
    cx.update_window(page.window.into(), |_, window, cx| {
        window.input("Sketch layout", cx);
        window.render_frame(cx);
    })
    .unwrap();
    page.click(cx, "board-save");
    let add_cmds = page.asked();
    let ProjectCommand::Board {
        board_id: Some(target_bid),
        action,
        revision,
        ..
    } = &add_cmds[0]
    else {
        panic!("expected targeted Board command, got {add_cmds:?}");
    };
    assert_eq!(target_bid, &design_id);
    let updated = book
        .change_board_in(
            "kitchen",
            Some(target_bid),
            *revision,
            action.clone(),
            Timestamp(51),
        )
        .unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(updated)));
    assert!(page.shows(cx, ("board-card", 1u64)));
    assert!(page.shows(cx, "board-progress-track"));

    // Move card #1 from Design to Main board.
    page.click(cx, ("board-card-move", 1u64));
    page.click(cx, ("board-card-move-target", 100u64));
    let move_cmds = page.asked();
    let ProjectCommand::MoveCardToBoard {
        from_board,
        card_id,
        to_board,
        column,
        revision,
        ..
    } = &move_cmds[0]
    else {
        panic!("expected MoveCardToBoard, got {move_cmds:?}");
    };
    assert_eq!(from_board, &design_id);
    assert_eq!(*card_id, 1);
    assert_eq!(to_board, "main");
    assert_eq!(*column, BoardColumn::InProgress);
    let updated = book
        .move_card_to_board(
            "kitchen",
            from_board,
            *revision,
            *card_id,
            to_board,
            *column,
            Timestamp(52),
        )
        .unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(updated)));
    assert!(!page.shows(cx, ("board-card", 1u64)));

    // Rename Design board.
    page.click(cx, "board-rename");
    page.type_text(cx, "board-name-input", " UI");
    page.click(cx, "board-form-save");
    let rename_cmds = page.asked();
    let ProjectCommand::RenameBoard {
        board_id: r_bid,
        name: r_name,
        color_index: r_color,
        ..
    } = &rename_cmds[0]
    else {
        panic!("expected RenameBoard, got {rename_cmds:?}");
    };
    let updated = book
        .rename_board("kitchen", r_bid, r_name, *r_color, Timestamp(53))
        .unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(updated)));

    // Switch to Main board and verify card #1 is there.
    page.click(cx, ("board-tab", 0usize));
    assert!(page.shows(cx, ("board-card", 1u64)));

    // Check Light theme and 200% zoom don't panic or break controls.
    cx.update_window(page.window.into(), |_, window, cx| {
        Theme::change(ThemeMode::Light, None, cx);
        design::set_interface_scale(InterfaceScale::from_percent(200), cx);
        window.render_frame(cx);
        if window.try_find("project-inspector").is_none() {
            window.click("project-tools", cx);
            window.render_frame(cx);
        }
        assert!(window.find("board-switcher").visible());
        assert!(window.find("board-header").visible());
        Theme::change(ThemeMode::Dark, None, cx);
        design::set_interface_scale(InterfaceScale::default(), cx);
        window.render_frame(cx);
    })
    .unwrap();

    // Two-click delete confirmation on the extra board.
    page.click(cx, ("board-tab", 1usize));
    page.click(cx, "board-delete");
    assert_eq!(page.asked().len(), 0);
    page.click(cx, "board-delete");
    let del_cmds = page.asked();
    assert!(matches!(
        del_cmds.as_slice(),
        [ProjectCommand::DeleteBoard { id, board_id }] if id == "kitchen" && board_id == &design_id
    ));
    let updated = book
        .delete_board("kitchen", &design_id, Timestamp(54))
        .unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(updated)));
    assert!(!page.shows(cx, "board-delete"));
}
