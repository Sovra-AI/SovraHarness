//! Link picking must never index a folder or send an earlier chat request.
use super::{Page, kitchen, open, settle};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext};
use sovra_core::{
    Command, NavTab,
    code::CodeCommand,
    models::InterfaceScale,
    projects::{ProjectCommand, ProjectEvent},
};
use sovra_ui::design;

const KEY: &str = "/test/kitchen";

fn picker(cx: &mut TestAppContext) -> Page {
    let page = open(cx, 1280., 1200., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.pick(cx, "project-add", "project-add-code");
    assert!(page.shows(cx, "project-code-loading"));
    assert_eq!(code_commands(&page), [CodeCommand::ListProjects]);
    page
}

fn code_commands(page: &Page) -> Vec<CodeCommand> {
    std::iter::from_fn(|| page.commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::Code(code) => Some(code),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn a_coding_link_waits_for_confirmation_and_unlinking_keeps_code_and_files(
    cx: &mut TestAppContext,
) {
    let page = picker(cx);
    page.tell(
        cx,
        ProjectEvent::CodingProjects(Err("Cannot read Code".into())),
    );
    page.click(cx, "project-code-retry");
    assert_eq!(code_commands(&page), [CodeCommand::ListProjects]);
    page.tell(
        cx,
        ProjectEvent::CodingProjects(Ok(vec![KEY.into(), "/other/kitchen".into()])),
    );
    page.click(cx, ("project-code-link", 0usize));
    let request = |linked| ProjectCommand::SetCodeLink {
        id: "kitchen".into(),
        folder: KEY.into(),
        linked,
    };
    assert_eq!(page.asked(), [request(true)]);
    assert!(!page.shows(cx, "project-code-title"));
    let mut project = kitchen();
    project.code_projects.push(KEY.into());
    project.revision += 1;
    page.tell(cx, ProjectEvent::Changed(Box::new(project.clone())));
    page.click(cx, "project-code-done");
    page.click(cx, ("project-code-unlink", 0usize));
    assert_eq!(page.asked(), [request(false)]);
    project.code_projects.clear();
    project.revision += 1;
    page.tell(cx, ProjectEvent::Changed(Box::new(project)));
    assert!(!page.shows(cx, "project-code-title"));
    assert!(
        page.shows(cx, "project-context"),
        "the files are still here"
    );
}

#[gpui_kit::test]
fn open_a_link_targets_code_without_a_chat_turn_or_a_new_directory(cx: &mut TestAppContext) {
    let mut project = kitchen();
    project.code_projects.push(KEY.into());
    let page = open(cx, 1280., 1000., vec![project]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, ("project-code-open", 0usize));
    assert_eq!(
        code_commands(&page),
        [CodeCommand::OpenLinked {
            folder: KEY.into(),
            add_to: None
        }]
    );
    assert_eq!(
        page.shell
            .read_with(cx, |shell, _| shell.workspace().active_tab),
        NavTab::Code
    );
}

#[gpui_kit::test]
fn only_the_folder_chosen_by_the_person_can_start_a_new_coding_project(cx: &mut TestAppContext) {
    let page = picker(cx);
    page.tell(cx, ProjectEvent::CodingProjects(Ok(vec![])));
    assert!(page.shows(cx, "project-code-empty"));
    page.click(cx, "project-code-choose");
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files && !options.multiple);
        None
    });
    settle(cx);
    assert_eq!(code_commands(&page).len(), 0);
    page.click(cx, "project-code-choose");
    cx.simulate_path_prompt_response(|_| Some(vec![KEY.into()]));
    settle(cx);
    assert_eq!(
        code_commands(&page),
        [CodeCommand::OpenLinked {
            folder: KEY.into(),
            add_to: Some("kitchen".into())
        }]
    );
}

#[gpui_kit::test]
fn long_coding_links_fit_the_project_at_every_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 820., 200)] {
        let mut project = kitchen();
        project
            .code_projects
            .push(format!("/test/{}", "word".repeat(100)));
        let page = open(cx, width, height, vec![project]);
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        cx.update_window(page.window.into(), |_, window, cx| {
            page.shell
                .update(cx, |shell, cx| shell.select_tab(NavTab::Projects, cx));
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
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, Some(window), cx);
                window.render_frame(cx);
                let area = window.find("projects-page").bounds();
                for name in ["project-code-open", "project-code-unlink"] {
                    let b = window.find((name, 0usize)).bounds();
                    assert!(
                        b.left() >= area.left() && b.right() <= area.right(),
                        "{name} {b:?} in {area:?}"
                    );
                }
            }
        })
        .unwrap();
    }
}
