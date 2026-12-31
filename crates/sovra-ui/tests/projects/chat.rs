//! The project page starts a real, scoped conversation. Opening the page,
//! switching projects or choosing a starter must never send the draft.
use super::{
    Command, InterfaceScale, Page, ProjectCommand, TestAppContext, design, garden, kitchen, open,
    open_card, press, settle,
};
use gpui_kit::AppContext as _;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;

fn project_page(cx: &mut TestAppContext) -> Page {
    let page = open(cx, 1280., 900., vec![kitchen(), garden()]);
    page.go(cx);
    page.asked();
    open_card(&page, cx, "Kitchen refit");
    page
}

fn assert_unsent(page: &Page) {
    while let Ok(command) = page.commands.try_recv() {
        assert!(
            !matches!(
                command,
                Command::Projects(ProjectCommand::AddChat { .. })
                    | Command::RunPrompt { .. }
                    | Command::RunWithFiles { .. }
            ),
            "a draft must neither create a chat nor send a message"
        );
    }
}

fn prompts(page: &Page) -> Vec<(String, String)> {
    let mut linked = Vec::new();
    let mut requests = Vec::new();
    while let Ok(command) = page.commands.try_recv() {
        match command {
            Command::Projects(ProjectCommand::AddChat { id, session_id }) => {
                linked.push((id, session_id));
            }
            Command::RunPrompt {
                session_id,
                prompt,
                context,
            } => {
                let context = context.expect("the prompt includes its project");
                let id = context
                    .expected_project()
                    .expect("the project is required")
                    .to_owned();
                assert!(
                    linked.contains(&(id.clone(), session_id)),
                    "link the chat before sending"
                );
                requests.push((id, prompt));
            }
            _ => {}
        }
    }
    requests
}

fn type_here(page: &Page, text: &str, cx: &mut TestAppContext) {
    cx.update_window(page.window.into(), |_, window, cx| {
        window.input(text, cx);
        window.render_frame(cx);
    })
    .expect("project window");
    settle(cx);
}

#[gpui_kit::test]
fn the_real_composer_and_slash_menu_stay_inside_projects(cx: &mut TestAppContext) {
    let page = project_page(cx);
    assert!(page.shows(cx, "chat-composer-input"));
    page.type_text(cx, "chat-composer-input", "/no");
    assert!(page.shows(cx, "skill-command-menu"));
    assert_unsent(&page);
    page.shell.read_with(cx, |shell, _| {
        assert_eq!(shell.workspace().active_tab, super::NavTab::Projects);
        assert_eq!(shell.workspace().chat_project().unwrap().id, "kitchen");
    });
}

#[gpui_kit::test]
fn project_note_starter_sends_once_on_enter_and_keeps_the_chat_in_context(cx: &mut TestAppContext) {
    let page = project_page(cx);
    assert!(page.shows(cx, "sovra-composer-bar"));
    page.click(cx, "project-chat-note");
    type_here(&page, "Check delivery", cx);
    assert!(
        !page.shows(cx, "project-chat-todo"),
        "a starter must not replace a draft"
    );
    assert_unsent(&page);
    press(&page, cx, "enter");
    assert_eq!(
        prompts(&page),
        [("kitchen".to_owned(), "Add note: Check delivery".to_owned())]
    );
    assert!(page.shows(cx, "chat-project-strip"));
    assert!(page.shows(cx, "chat-project-help"));
    page.click(cx, "project-first-meeting");
    assert!(page.shows(cx, "project-meetings-panel"));
    assert!(page.shows(cx, "chat-composer-input"));
}

#[gpui_kit::test]
fn unsent_project_message_stays_with_its_project_and_can_be_sent_from_the_board(
    cx: &mut TestAppContext,
) {
    let page = project_page(cx);
    page.click(cx, "project-chat-todo");
    type_here(&page, "call Malik tomorrow at 9am", cx);
    page.click(cx, "project-back");
    open_card(&page, cx, "Garden");
    assert!(page.shows(cx, "project-chat-meeting"));
    page.click(cx, "project-chat-meeting");
    type_here(&page, "Site visit", cx);
    page.click(cx, "project-back");
    open_card(&page, cx, "Kitchen refit");
    page.click(cx, ("project-board", 0usize));
    assert_unsent(&page);
    page.click(cx, "composer-send-btn");
    assert_eq!(
        prompts(&page),
        [(
            "kitchen".to_owned(),
            "Add a task to call Malik tomorrow at 9am".to_owned()
        )]
    );
}

#[gpui_kit::test]
fn another_project_mention_does_not_redirect_a_private_message(cx: &mut TestAppContext) {
    let page = project_page(cx);
    page.type_text(
        cx,
        "chat-composer-input",
        "@Garden add note: keep this private",
    );
    page.click(cx, "composer-send-btn");
    assert!(page.shows(cx, "skill-command-notice"));
    assert_unsent(&page);
    assert!(
        !page.shows(cx, "project-chat-note"),
        "the project still holds the draft"
    );
}

#[gpui_kit::test]
fn switching_views_keeps_the_existing_draft_and_never_sends_it(cx: &mut TestAppContext) {
    let page = project_page(cx);
    page.type_text(cx, "chat-composer-input", "Unfinished message");
    page.click(cx, ("project-board", 0usize));
    page.pick(cx, "project-more", "project-expand");
    assert!(!page.shows(cx, "chat-composer-input"));
    page.click(cx, "project-tools");
    assert!(page.shows(cx, "chat-composer-input"));
    assert_unsent(&page);
    page.click(cx, "composer-send-btn");
    assert_eq!(
        prompts(&page),
        [("kitchen".into(), "Unfinished message".into())]
    );
    assert!(page.shows(cx, "project-workspace"));
}

#[gpui_kit::test]
fn project_history_and_regular_drafts_stay_separate(cx: &mut TestAppContext) {
    let page = open(cx, 1440., 900., vec![kitchen()]);
    let ordinary = page
        .shell
        .read_with(cx, |shell, _| shell.workspace().session_id.clone());
    page.type_text(cx, "chat-composer-input", "Personal draft");
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    ask_project(&page, cx, "Add note: Delivery");
    assert_eq!(
        prompts(&page),
        [("kitchen".into(), "Add note: Delivery".into())]
    );
    page.click(cx, "project-history");
    assert!(page.shows(cx, ("project-chat", 0usize)));
    assert!(!page.shows(cx, ("chat-thread-row", 0usize)));
    cx.update_window(page.window.into(), |_, window, cx| {
        super::click_in_sidebar(window, "nav-chat", cx);
        window.render_frame(cx);
    })
    .unwrap();
    settle(cx);
    assert!(!page.shows(cx, "project-workspace"));
    assert!(!page.shows(cx, ("chat-thread-row", 0usize)));
    page.shell.read_with(cx, |shell, _| {
        assert_eq!(shell.workspace().session_id, ordinary);
    });
    page.click(cx, "composer-send-btn");
    assert!(std::iter::from_fn(||page.commands.try_recv().ok()).any(|command|matches!(command,
        Command::RunPrompt{session_id,prompt,..} if session_id==ordinary && prompt=="Personal draft")));
}

#[gpui_kit::test]
fn project_chat_controls_fit_narrow_and_wide_windows_in_both_themes(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let page = open(cx, width, height, vec![kitchen()]);
        cx.update_window(page.window.into(), |_, window, cx| {
            page.shell.update(cx, |shell, cx| {
                shell.select_tab(super::NavTab::Projects, cx);
            });
            window.render_frame(cx);
            window.scroll(
                "projects-page",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(super::px(0.), super::px(-200.))),
                cx,
            );
            window.render_frame(cx);
            window.click(("project-card", 0usize), cx);
            window.render_frame(cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, Some(window), cx);
                window.render_frame(cx);
                let area = window.find("project-workspace").bounds();
                for id in [
                    "sovra-composer-bar",
                    "chat-composer-input",
                    "composer-send-btn",
                    "project-chat-note",
                    "project-chat-todo",
                    "project-chat-meeting",
                    "project-chat-help",
                    "project-tools",
                ] {
                    let item = window.find(id).bounds();
                    assert!(
                        item.left() >= area.left() && item.right() <= area.right(),
                        "{id} {item:?} in {area:?} at {scale}%"
                    );
                }
                assert_eq!(window.find("composer-send-btn").disabled(), Some(true));
                let input = window.find("chat-composer-input").bounds();
                let header = window.find("project-workspace-header").bounds();
                assert!(
                    input.top() >= header.bottom() && input.bottom() <= area.bottom(),
                    "{input:?} outside {area:?}"
                );
                if let Some(panel) = window.try_find("project-inspector") {
                    assert!(input.right() <= panel.bounds().left());
                }
            }
        })
        .expect("project window");
    }
}

fn ask_project(page: &Page, cx: &mut TestAppContext, request: &str) {
    page.type_text(cx, "chat-composer-input", request);
    page.click(cx, "composer-send-btn");
}

fn ask_chat(page: &Page, cx: &mut TestAppContext, request: &str) {
    cx.update_window(page.window.into(), |_, window, cx| {
        page.shell.update(cx, |shell, cx| {
            shell.select_tab(super::NavTab::Chat, cx);
            shell.fill_composer_draft(&format!("@project Kitchen refit: {request}"), window, cx);
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
    })
    .expect("chat window");
    settle(cx);
}

fn assert_only_navigation(page: &Page) {
    while let Ok(command) = page.commands.try_recv() {
        match command {
            Command::Projects(
                ProjectCommand::AddChat { .. }
                | ProjectCommand::Load
                | ProjectCommand::LoadChats { .. },
            ) => {}
            Command::Projects(other) => panic!("a review must not change the project: {other:?}"),
            Command::RunPrompt { .. } | Command::RunWithFiles { .. } => {
                panic!("navigation should stay local")
            }
            Command::Group(super::GroupCommand::Project(_)) => panic!("sharing needs a review"),
            _ => {}
        }
    }
}

#[gpui_kit::test]
fn named_actions_reuse_the_project_controls_and_leave_saves_to_the_person(cx: &mut TestAppContext) {
    let page = project_page(cx);
    ask_project(&page, cx, "Open board");
    assert!(page.shows(cx, "board-help"));
    ask_project(&page, cx, "Open meetings");
    assert!(page.shows(cx, "project-meetings-panel"));
    for (request, panel) in [
        ("Open sources", "project-sources"),
        ("Show chats", "project-chats"),
        ("Add chat", "project-chats-panel"),
        ("Add to project", "project-add-panel"),
        ("Link coding project", "project-code-picker"),
        ("Rename project", "project-rename-save"),
        ("Project instructions", "project-about-panel"),
        ("Open project", "project-chat-note"),
    ] {
        ask_chat(&page, cx, request);
        assert!(page.shows(cx, panel), "missing {panel} for {request}");
    }
    assert_only_navigation(&page);
}

#[gpui_kit::test]
fn editing_a_meeting_or_its_board_card_from_chat_preserves_unfinished_work(
    cx: &mut TestAppContext,
) {
    use sovra_core::projects::MeetingDraft;
    let mut book = super::ProjectBook::new(vec![kitchen()]);
    let project = book
        .save_meeting(
            "kitchen",
            MeetingDraft {
                id: "visit".into(),
                title: "Site visit".into(),
                revision: 0,
                notes: "Action: Call Malik".into(),
                add_actions: true,
                board_id: None,
            },
            super::Timestamp(6),
        )
        .expect("meeting with one task");
    let page = open(cx, 1440., 1400., vec![project]);
    page.asked();
    ask_chat(&page, cx, "edit meeting site visit");
    assert!(page.shows(cx, "meeting-editor"));
    type_here(&page, " follow-up", cx);
    ask_project(&page, cx, "Edit card #1");
    assert!(page.shows(cx, "board-editor"));
    ask_project(&page, cx, "Edit meeting Missing");
    assert!(page.shows(cx, "projects-notice"));
    assert!(page.shows(cx, "meeting-editor"));
    assert_only_navigation(&page);
    page.click(cx, "meeting-save");
    let requests = page.asked();
    let [ProjectCommand::SaveMeeting { id, meeting }] = requests.as_slice() else {
        panic!("unexpected save: {requests:?}")
    };
    assert_eq!(id, "kitchen");
    assert_eq!(meeting.id, "visit");
    assert_eq!(meeting.title, "Site visit follow-up");
    assert_eq!(meeting.notes, "Action: Call Malik");
}

#[gpui_kit::test]
fn unmatched_project_actions_do_not_open_the_wrong_editor_or_folder(cx: &mut TestAppContext) {
    let page = project_page(cx);
    for (request, panel, missing) in [
        ("Edit card #99", "board-help", "board-editor"),
        (
            "Open meeting Weekly",
            "project-meetings-panel",
            "meeting-editor",
        ),
        (
            "Open coding project Outside",
            "project-code-picker",
            "project-code-unlink",
        ),
    ] {
        ask_chat(&page, cx, request);
        assert!(page.shows(cx, "projects-notice"), "{request}");
        assert!(page.shows(cx, panel), "{request}");
        assert!(!page.shows(cx, missing));
    }
    assert_only_navigation(&page);
}

#[gpui_kit::test]
fn sharing_by_name_requires_one_writable_group_then_a_separate_review(cx: &mut TestAppContext) {
    use sovra_core::group::{GroupEvent, GroupId};
    let page = project_page(cx);
    super::in_family(&page, cx, Vec::new());
    ask_project(&page, cx, "Share project with Family");
    assert!(page.shows(cx, "project-share-audience"));
    assert!(page.shows(cx, "project-share-prepare"));
    assert!(!page.shows(cx, "project-share-send"));
    assert_only_navigation(&page);
    let family = super::family_projects(Vec::new());
    let mut copy = family.clone();
    copy.audience.id = GroupId([88; 32]);
    let mut read_only = family.clone();
    read_only.audience.can_share = false;
    for groups in [vec![family, copy], vec![read_only], Vec::new()] {
        super::group_tells(&page, cx, GroupEvent::ProjectGroups(groups));
        ask_chat(&page, cx, "Share with Family");
        assert!(page.shows(cx, "projects-notice"));
        assert!(!page.shows(cx, "project-share-prepare"));
        assert!(!page.shows(cx, "project-share-send"));
        assert_only_navigation(&page);
    }
}

#[gpui_kit::test]
fn recording_requests_only_select_a_source_for_explicit_local_review(cx: &mut TestAppContext) {
    let page = project_page(cx);
    for (request, label) in [
        ("Record screen", "Screen"),
        ("Record computer audio", "Computer audio"),
        ("Record microphone", "Microphone"),
        ("Record", "Microphone"),
    ] {
        ask_chat(&page, cx, request);
        assert!(page.shows(cx, "record-options"));
        assert!(page.shows(cx, "record-consent"));
        cx.update_window(page.window.into(), |_, window, _| {
            let expected = format!("Start recording · {label}");
            assert_eq!(window.find("record-start").label(), Some(expected.as_str()));
        })
        .expect("recording options");
        assert!(!page.shows(cx, "recording-banner"));
        assert_only_navigation(&page);
    }
}

#[gpui_kit::test]
fn same_project_mention_and_shift_enter_keep_a_multiline_note_together(cx: &mut TestAppContext) {
    let page = project_page(cx);
    page.type_text(
        cx,
        "chat-composer-input",
        "@project Kitchen refit: Add note Budget: Quote",
    );
    press(&page, cx, "shift-enter");
    type_here(&page, "Save delivery costs too.", cx);
    assert_unsent(&page);
    press(&page, cx, "enter");
    assert_eq!(
        prompts(&page),
        [(
            "kitchen".to_owned(),
            "Add note Budget: Quote\nSave delivery costs too.".to_owned()
        )]
    );
}

#[gpui_kit::test]
fn a_chat_search_stays_behind_when_a_command_opens_another_project(cx: &mut TestAppContext) {
    let page = project_page(cx);
    ask_project(&page, cx, "Add note: Delivery");
    page.click(cx, "project-back");
    open_card(&page, cx, "Garden");
    ask_project(&page, cx, "Add note: Seeds");
    page.see(cx, "project-history");
    page.type_text(cx, "project-find-chat", "nothing is called this");
    assert!(page.shows(cx, "project-no-match"));
    ask_chat(&page, cx, "Show chats");
    assert!(page.shows(cx, "project-chats"));
    assert!(
        page.shows(cx, ("project-chat", 0usize)),
        "the kitchen's chat is not hidden by a search in the garden"
    );
}

/// "Show recordings" narrows the list. Asked for all of it later, all of it is there.
#[gpui_kit::test]
fn all_artifacts_are_listed_again_after_the_recordings(cx: &mut TestAppContext) {
    let page = project_page(cx);
    ask_project(&page, cx, "Show recordings");
    let chosen = |cx: &mut TestAppContext| {
        cx.update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.find("project-filter-recordings").checked()
        })
        .expect("project window")
    };
    assert!(chosen(cx).is_some_and(|on| on), "only recordings");
    press(&page, cx, "escape");
    page.click(cx, "project-saved-tab");
    assert!(chosen(cx).is_some_and(|on| !on), "everything");
}

/// A message about one request has nothing to say about the next one.
#[gpui_kit::test]
fn a_message_goes_with_the_next_request(cx: &mut TestAppContext) {
    let page = project_page(cx);
    ask_project(&page, cx, "Open board Nowhere");
    assert!(page.shows(cx, "projects-notice"));
    ask_project(&page, cx, "Open meetings");
    assert!(!page.shows(cx, "projects-notice"));
    ask_project(&page, cx, "Open Main board");
    assert!(page.shows(cx, "board-help") && !page.shows(cx, "projects-notice"));
    ask_project(&page, cx, "Open project");
    ask_project(&page, cx, "Open boards");
    assert!(page.shows(cx, "board-help"));
    assert_only_navigation(&page);
}
