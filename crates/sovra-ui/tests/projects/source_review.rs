//! Adding a source from chat needs a separate, local choice. Never delegate the
//! path to a model, and never attach to a project other than the one reviewed.
use super::{Command, Page, ProjectCommand, TestAppContext, garden, kitchen, open, press, settle};
use gpui_kit::AppContext as _;
use gpui_kit::test::TestWindowExt as _;

const REPORTS: &str = if cfg!(windows) {
    r"C:\Users\Ann\Reports"
} else {
    "/home/Ann/Reports"
};

fn ask(page: &Page, cx: &mut TestAppContext, text: &str) {
    cx.update_window(page.window.into(), |_, window, cx| {
        page.shell.update(cx, |shell, cx| {
            shell.fill_composer_draft(text, window, cx);
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
    })
    .expect("project window");
    settle(cx);
}

fn additions(page: &Page) -> Vec<ProjectCommand> {
    std::iter::from_fn(|| page.commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::FileIndex(
                sovra_core::file_index::IndexCommand::AddRoots { .. }
                | sovra_core::file_index::IndexCommand::AddRoot { .. },
            ) => {
                panic!("project paths must not open the global index");
            }
            Command::RunPrompt { .. } | Command::RunWithFiles { .. } => {
                panic!("a local path must not be sent to a model");
            }
            Command::Projects(command @ ProjectCommand::AddPaths { .. }) => Some(command),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn review_cannot_grant_access_on_enter_and_cancel_keeps_the_draft(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 900., vec![kitchen(), garden()]);
    let path = if cfg!(windows) {
        r"C:\Users\Ann\Design docs"
    } else {
        "/home/Ann/Design docs"
    };
    ask(
        &page,
        cx,
        &format!("@project Kitchen refit: add this folder \"{path}\""),
    );
    assert!(page.shows(cx, "project-source-confirm"));
    assert_eq!(additions(&page).len(), 0);
    press(&page, cx, "enter");
    assert_eq!(additions(&page).len(), 0);
    page.click(cx, "project-source-cancel");
    assert_eq!(additions(&page).len(), 0);
    page.click(cx, "composer-send-btn");
    assert!(page.shows(cx, "project-source-confirm"));
    page.click(cx, "project-source-confirm");
    assert_eq!(
        additions(&page),
        [ProjectCommand::AddPaths {
            id: "kitchen".into(),
            paths: vec![path.into()],
        }]
    );
}

#[gpui_kit::test]
fn relative_path_is_kept_for_correction_without_a_model_call(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 900., vec![kitchen()]);
    ask(
        &page,
        cx,
        "@project Kitchen refit: add this folder ../other",
    );
    assert!(!page.shows(cx, "project-source-confirm"));
    assert!(page.shows(cx, "skill-command-notice"));
    assert_eq!(additions(&page).len(), 0);
}

#[gpui_kit::test]
fn a_project_folder_shortcut_never_connects_the_global_index(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 900., vec![kitchen()]);
    let path = REPORTS;
    ask(
        &page,
        cx,
        &format!("@project Kitchen refit: /index-folder {path}"),
    );
    assert!(page.shows(cx, "project-source-confirm"));
    assert_eq!(additions(&page).len(), 0);
    page.click(cx, "project-source-confirm");
    assert_eq!(
        additions(&page),
        [ProjectCommand::AddPaths {
            id: "kitchen".into(),
            paths: vec![path.into()]
        }]
    );
}

#[gpui_kit::test]
fn project_skill_links_open_the_project_panels_and_keep_the_chat(cx: &mut TestAppContext) {
    let page = open(cx, 1600., 900., vec![kitchen()]);
    ask(&page, cx, "@project Kitchen refit: /agents");
    assert!(page.shows(cx, "project-team-help"));
    let chat = page
        .shell
        .read_with(cx, |s, _| s.workspace().session_id.clone());
    ask(&page, cx, "bring up my camban board");
    assert!(page.shows(cx, "board-help"));
    ask(&page, cx, "/artifacts");
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("help-open-action").label(),
            Some("Open saved work")
        );
    })
    .unwrap();
    page.click(cx, "help-open-action");
    assert!(page.shows(cx, "project-artifact-search"));
    page.shell.read_with(cx, |s, _| {
        assert_eq!(s.workspace().session_id, chat);
        assert_eq!(s.workspace().active_tab, super::NavTab::Projects);
    });
    assert_eq!(additions(&page).len(), 0);
}

#[gpui_kit::test]
fn named_file_opens_only_the_matching_enabled_project_source(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 900., vec![kitchen()]);
    ask(&page, cx, "@project Kitchen refit: Open file plan.pdf");
    let received = page.asked();
    assert!(received.iter().any(|c| matches!(c,
        ProjectCommand::ReadSource { id, path, .. } if id == "kitchen" && path == std::path::Path::new("/data/projects/kitchen/plan.pdf")
    )));
    for query in [
        "Open note Sizes",
        "Open folder plan.pdf",
        "Open file missing.pdf",
    ] {
        ask(&page, cx, query);
        assert!(
            !page
                .asked()
                .iter()
                .any(|c| matches!(c, ProjectCommand::ReadSource { .. }))
        );
    }
}

#[gpui_kit::test]
fn a_team_request_runs_once_in_the_same_project(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 900., vec![kitchen()]);
    ask(&page, cx, "@project Kitchen refit: /team Compare two plans");
    let turns = std::iter::from_fn(|| page.commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::Teams(sovra_core::teams::TeamCommand::Run {
                context,
                prompt,
                room,
                ..
            }) => {
                assert_eq!(context.expected_project(), Some("kitchen"));
                assert!(room.is_team_chat());
                Some(prompt)
            }
            Command::RunPrompt { .. } => panic!("the team should receive this question"),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(turns, ["Compare two plans"]);
}

#[gpui_kit::test]
fn a_changed_draft_invalidates_a_pending_review(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 900., vec![kitchen()]);
    let path = REPORTS;
    ask(
        &page,
        cx,
        &format!("@project Kitchen refit: Add folder {path}"),
    );
    assert!(page.shows(cx, "project-source-confirm"));
    cx.update_window(page.window.into(), |_, window, cx| {
        page.shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("Add note: a different draft", window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    page.click(cx, "project-source-confirm");
    assert_eq!(additions(&page).len(), 0);
    assert!(page.shows(cx, "skill-command-notice"));
}

#[gpui_kit::test]
fn source_review_keeps_both_choices_reachable(cx: &mut TestAppContext) {
    use gpui_kit::component::{Theme, ThemeMode};
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let page = open(cx, width, height, vec![kitchen()]);
        let path = REPORTS;
        ask(
            &page,
            cx,
            &format!(
                "@project Kitchen refit: Add folder {path}/{}",
                "x".repeat(120)
            ),
        );
        cx.update_window(page.window.into(), |_, window, cx| {
            super::design::set_interface_scale(super::InterfaceScale::from_percent(scale), cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, Some(window), cx);
                window.render_frame(cx);
                for id in ["project-source-cancel", "project-source-confirm"] {
                    let button = window.find(id);
                    let rect = button.bounds();
                    assert!(button.visible(), "{id} at {width} and {scale}%");
                    assert!(
                        rect.left() >= super::px(0.) && rect.right() <= super::px(width),
                        "{id} {rect:?}"
                    );
                    assert!(
                        rect.top() >= super::px(0.) && rect.bottom() <= super::px(height),
                        "{id} {rect:?}"
                    );
                }
            }
        })
        .unwrap();
    }
}
