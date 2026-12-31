//! Project meetings use a real board reducer and the same events as a paired phone.
use super::{
    InterfaceScale, Page, ProjectBook, ProjectCommand, ProjectEvent, TestAppContext, Timestamp,
    design, garden, kitchen, open, open_card, press, settle,
};
use gpui_kit::AppContext as _;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use sovra_core::projects::{BoardAction, BoardColumn, MeetingDraft};

fn begin(cx: &mut TestAppContext) -> (Page, ProjectBook) {
    let project = kitchen();
    let page = open(cx, 1440., 1400., vec![project.clone(), garden()]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    page.click(cx, "project-first-meeting");
    assert!(page.shows(cx, "project-meetings-panel"));
    assert!(page.shows(cx, "meeting-editor"));
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("meeting-save").disabled(), Some(true));
        window.input("Monday planning", cx);
        window.render_frame(cx);
    })
    .expect("headless window is available");
    press(&page, cx, "enter");
    page.asked();
    (page, ProjectBook::new(vec![project]))
}

fn type_here(page: &Page, cx: &mut TestAppContext, text: &str) {
    cx.update_window(page.window.into(), |_, window, cx| {
        window.input(text, cx);
        window.render_frame(cx);
    })
    .expect("headless window is available");
    settle(cx);
}

fn save(page: &Page, cx: &mut TestAppContext) -> MeetingDraft {
    page.click(cx, "meeting-save");
    let sent = page.asked();
    let [ProjectCommand::SaveMeeting { id, meeting }] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    assert_eq!(id, "kitchen");
    assert!(page.shows(cx, "meeting-editor"));
    meeting.clone()
}

fn saved(
    page: &Page,
    cx: &mut TestAppContext,
    book: &mut ProjectBook,
    meeting: MeetingDraft,
    added: usize,
) {
    let meeting_id = meeting.id.clone();
    let project = book
        .save_meeting("kitchen", meeting, Timestamp(40))
        .expect("valid meeting");
    page.tell(cx, ProjectEvent::Changed(Box::new(project)));
    assert!(
        page.shows(cx, "meeting-editor"),
        "An update from a phone cannot clear a desktop draft"
    );
    page.tell(
        cx,
        ProjectEvent::MeetingSaved {
            id: "kitchen".into(),
            meeting_id,
            added,
        },
    );
    assert!(!page.shows(cx, "meeting-editor"));
    assert!(page.shows(cx, ("meeting-open", 0usize)));
}

#[gpui_kit::test]
fn preview_save_reopen_and_follow_cards_across_board_changes(cx: &mut TestAppContext) {
    let (page, mut book) = begin(cx);
    type_here(&page, cx, "Approved the samples.\nAlex will pick tiles");
    page.click(cx, "meeting-action");
    type_here(&page, cx, "Call the supplier tomorrow at 9am");
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("meeting-add-cards").checked(), Some(false));
    })
    .unwrap();
    page.click(cx, "meeting-add-cards");
    for i in 0..2usize {
        assert!(page.shows(cx, ("meeting-preview", i)));
    }
    let meeting = save(&page, cx);
    assert_eq!(meeting.title, "Monday planning");
    assert_eq!(
        meeting.notes,
        "Approved the samples.\nAlex will pick tiles\nAction: Call the supplier tomorrow at 9am"
    );
    assert!(meeting.add_actions);
    assert_eq!(meeting.revision, 0);
    saved(&page, cx, &mut book, meeting, 2);
    page.see(cx, ("project-board", 0usize));
    assert!(page.shows(cx, ("board-card", 1u64)));
    assert!(page.shows(cx, ("board-reminder-at", 2u64)));
    let newer = book
        .change_board(
            "kitchen",
            1,
            BoardAction::Move {
                id: 1,
                column: BoardColumn::Done,
            },
            Timestamp(43),
        )
        .unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(newer)));
    page.see(cx, "project-meetings");
    page.click(cx, ("meeting-open", 0usize));
    assert!(page.shows(cx, "meeting-date"));
    assert!(!page.shows(cx, "meeting-add-cards"));
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("meeting-card", 1u64)).label(),
            Some("Done · Alex will pick tiles")
        );
        assert!(
            window
                .find(("meeting-card", 2u64))
                .label()
                .unwrap()
                .contains("09:00")
        );
    })
    .expect("headless window is available");
    page.click(cx, "meeting-action");
    type_here(&page, cx, "Get a second quote");
    page.click(cx, "meeting-add-cards");
    assert!(!page.shows(cx, ("meeting-preview", 1usize)));
    let meeting = save(&page, cx);
    assert_eq!(meeting.revision, 1);
    saved(&page, cx, &mut book, meeting, 1);
    let project = book.get("kitchen").unwrap();
    assert_eq!(project.meetings.len(), 1);
    assert_eq!(project.board.cards.len(), 3);
    assert_eq!(project.board.cards[0].column, BoardColumn::Done);
}

#[gpui_kit::test]
fn a_notes_only_draft_survives_escape_switching_projects_and_a_failed_save(
    cx: &mut TestAppContext,
) {
    let (page, mut book) = begin(cx);
    type_here(&page, cx, "Action: Choose taps");
    assert!(page.shows(cx, "meeting-add-cards"));
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("meeting-add-cards").checked(), Some(false));
    })
    .unwrap();
    press(&page, cx, "escape");
    page.click(cx, "project-back");
    open_card(&page, cx, "Garden");
    assert!(!page.shows(cx, "meeting-editor"));
    assert!(
        !page.shows(cx, "project-meeting-draft"),
        "one project's draft is not another's"
    );
    page.click(cx, "project-back");
    open_card(&page, cx, "Kitchen refit");
    page.click(cx, "project-meeting-draft");
    page.asked();
    let first = save(&page, cx);
    assert_eq!(first.notes, "Action: Choose taps");
    assert!(!first.add_actions);
    page.tell(
        cx,
        ProjectEvent::MeetingSaved {
            id: "garden".into(),
            meeting_id: first.id.clone(),
            added: 0,
        },
    );
    assert!(page.shows(cx, "meeting-editor"));
    page.tell(
        cx,
        ProjectEvent::MeetingSaveFailed {
            id: "kitchen".into(),
            meeting_id: first.id.clone(),
            message: "Try again".into(),
        },
    );
    assert!(page.shows(cx, "projects-notice"));
    page.click(cx, "projects-notice-close");
    let retry = save(&page, cx);
    assert_eq!(first, retry);
    saved(&page, cx, &mut book, retry, 0);
    assert_eq!(book.get("kitchen").unwrap().board.cards.len(), 0);
    page.click(cx, ("meeting-open", 0usize));
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("meeting-add-cards").checked(), Some(false));
    })
    .unwrap();
    page.click(cx, "meeting-add-cards");
    let meeting = save(&page, cx);
    assert!(meeting.add_actions);
    saved(&page, cx, &mut book, meeting, 1);
    assert_eq!(book.get("kitchen").unwrap().board.cards.len(), 1);
}

#[gpui_kit::test]
fn concurrent_phone_edits_can_be_kept_without_recreating_cards(cx: &mut TestAppContext) {
    let (page, mut book) = begin(cx);
    type_here(&page, cx, "Action: Choose taps");
    page.click(cx, "meeting-add-cards");
    let mut phone = save(&page, cx);
    saved(&page, cx, &mut book, phone.clone(), 1);
    page.click(cx, ("meeting-open", 0usize));
    page.click(cx, "meeting-action");
    type_here(&page, cx, "Check the price");
    phone.revision = 1;
    phone.title = "New title from phone".into();
    let newer = book
        .save_meeting("kitchen", phone.clone(), Timestamp(48))
        .unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(newer)));
    assert!(page.shows(cx, "meeting-conflict"));
    assert!(!page.shows(cx, "meeting-add-cards"));
    let copy = save(&page, cx);
    assert_ne!(phone.id, copy.id);
    assert!(!copy.add_actions);
    assert!(copy.notes.contains("Check the price"));
    saved(&page, cx, &mut book, copy, 0);
    let project = book.get("kitchen").unwrap();
    assert_eq!(project.meetings.len(), 2);
    assert_eq!(project.meeting(&phone.id).unwrap().title, phone.title);
    assert_eq!(project.board.cards.len(), 1);
}

#[gpui_kit::test]
fn cancel_asks_before_discarding_written_notes(cx: &mut TestAppContext) {
    let (page, _) = begin(cx);
    type_here(&page, cx, "Keep these notes");
    page.click(cx, "meeting-cancel");
    assert!(page.shows(cx, "meeting-editor"));
    page.click(cx, "meeting-cancel");
    assert!(!page.shows(cx, "meeting-editor"));
    assert_eq!(page.asked().len(), 0);
}

fn shortcut(page: &Page, cx: &mut TestAppContext, text: &str) {
    cx.update_window(page.window.into(), |_, window, cx| {
        page.shell.update(cx, |shell, cx| {
            shell.fill_composer_draft(text, window, cx);
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
        if window.try_find("help-open-action").is_some() {
            window.click("help-open-action", cx);
            window.render_frame(cx);
        }
    })
    .expect("headless window is available");
    settle(cx);
}

#[gpui_kit::test]
fn meetings_shortcut_opens_the_named_or_current_project_and_otherwise_asks(
    cx: &mut TestAppContext,
) {
    let page = open(cx, 1440., 1120., vec![kitchen(), garden()]);
    shortcut(&page, cx, "/meetings ");
    assert!(page.shows(cx, "projects-list"));
    page.click(cx, ("project-card", 0usize));
    assert!(page.shows(cx, "project-meetings-panel"));
    assert!(page.shows(cx, "meetings-empty"));
    page.new_chat(cx);
    shortcut(&page, cx, "/meetings Kitchen refit");
    assert!(page.shows(cx, "project-meetings-panel"));
    page.new_chat(cx);
    assert_eq!(
        page.shell
            .read_with(cx, |s, _| s.workspace().chat_project().unwrap().id.clone()),
        "kitchen"
    );
    shortcut(&page, cx, "/meetings ");
    assert!(page.shows(cx, "project-meetings-panel"));
    page.new_chat(cx);
    shortcut(&page, cx, "/meetings Unknown");
    assert!(page.shows(cx, "projects-list"));
    assert!(page.shows(cx, "projects-notice"));
}

#[gpui_kit::test]
fn meeting_editor_reflows_in_both_themes_and_at_double_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let page = open(cx, width, height, vec![kitchen()]);
        shortcut(&page, cx, "/meetings Kitchen refit");
        page.click(cx, "meeting-new");
        press(&page, cx, "enter");
        type_here(&page, cx, &format!("Action: {}", "x".repeat(120)));
        cx.update_window(page.window.into(), |_, window, cx| {
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, Some(window), cx);
                window.render_frame(cx);
                let area = window.find("projects-page").bounds();
                for id in [
                    "project-overview",
                    "meeting-editor",
                    "meeting-title",
                    "meeting-notes",
                    "meeting-action",
                    "meeting-add-cards",
                    "meeting-save",
                    "meeting-cancel",
                ] {
                    let item = window.find(id).bounds();
                    assert!(
                        item.left() >= area.left() && item.right() <= area.right(),
                        "{id} {item:?} in {area:?} at {scale}"
                    );
                }
                let preview = window.find(("meeting-preview", 0usize)).bounds();
                assert!(preview.left() >= area.left() && preview.right() <= area.right());
            }
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn a_meeting_with_unsaved_changes_is_listed_once(cx: &mut TestAppContext) {
    let (page, mut book) = begin(cx);
    type_here(&page, cx, "The quote is approved");
    let first = save(&page, cx);
    saved(&page, cx, &mut book, first, 0);
    page.click(cx, "project-overview");
    assert!(page.shows(cx, ("project-meeting", 0usize)));
    page.click(cx, ("project-meeting", 0usize));
    page.type_text(cx, "meeting-notes", " and paid");
    press(&page, cx, "escape");
    assert!(page.shows(cx, "project-meeting-draft"));
    assert!(
        !page.shows(cx, ("project-meeting", 0usize)),
        "the saved line stands aside for it"
    );
    page.click(cx, "project-meeting-draft");
    assert!(page.shows(cx, "meeting-editor"));
}

#[gpui_kit::test]
fn the_list_of_meetings_opens_while_one_is_not_saved(cx: &mut TestAppContext) {
    let (page, mut book) = begin(cx);
    type_here(&page, cx, "The quote is approved");
    let first = save(&page, cx);
    saved(&page, cx, &mut book, first, 0);
    page.click(cx, "meeting-new");
    type_here(&page, cx, "Site visit");
    press(&page, cx, "escape");
    assert!(
        page.shows(cx, "meeting-draft") && !page.shows(cx, "meeting-editor"),
        "one step back from a meeting of the list is the list"
    );
    assert!(page.shows(cx, ("meeting-open", 0usize)));
    page.click(cx, "meeting-draft");
    assert!(page.shows(cx, "meeting-editor"));
    page.click(cx, "project-overview");
    assert!(page.shows(cx, "meeting-draft"));
    press(&page, cx, "escape");
    assert!(!page.shows(cx, "project-meetings-panel"));

    page.click(cx, "project-meetings");
    assert!(page.shows(cx, "meeting-draft"), "it asks for the list");
    page.click(cx, "project-overview");
    page.click(cx, "project-meeting-draft");
    assert!(page.shows(cx, "meeting-editor"));
    press(&page, cx, "escape");
    assert!(
        !page.shows(cx, "project-meetings-panel"),
        "it was opened from the project's page, and leads back there"
    );
}
