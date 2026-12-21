//! Projects: Code shows one project's agents at a time. Another project's agent
//! that waits is only marked beside that project's name; opening it (from the bell,
//! say) brings its project to the front.

use super::*;
use sovra_core::code::projects::ProjectChoice;

const RECIPES: &str = "/projects/recipes";

fn in_recipes(number: u32, id: &str, title: &str) -> CodeSessionSummary {
    CodeSessionSummary {
        folder: RECIPES.into(),
        ..numbered(number, id, title, Some("claude"))
    }
}

/// Two agents in the garden, the first open, and one in the recipes.
fn two_projects(cx: &mut TestAppContext, at: (f32, f32, u16)) -> Desk {
    desk_with(
        cx,
        at,
        &[
            numbered(1, "one", "Fix the login page", Some("claude")),
            numbered(2, "two", "Write the tests", Some("codex")),
            in_recipes(3, "soup", "Add a soup page"),
        ],
    )
}

fn project_row(folder: &str) -> String {
    format!("code-project-{folder}")
}

fn chosen(folder: &str) -> CodeEvent {
    CodeEvent::Projects(ProjectChoice {
        chosen: Some(folder.into()),
        hidden: Vec::new(),
    })
}

#[gpui_kit::test]
fn the_list_shows_one_projects_agents_and_marks_another_that_waits(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let desk = two_projects(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.starts("soup", cx);
            desk.asks("soup", step("c1", "Run the oven: make bake"), cx);
            desk.drain();
            desk.draw(cx, |window, cx| {
                open_list(window, cx);
                reveal(window, "code-session-list", project_row(PROJECT), cx);
                assert_eq!(
                    window.find(project_row(PROJECT)).label(),
                    Some("Project garden, showing"),
                    "{at:?}"
                );
                reveal(window, "code-session-list", project_row(RECIPES), cx);
                assert_eq!(
                    window.find(project_row(RECIPES)).label(),
                    Some("Show project recipes, 1 needs you"),
                    "another project's agent is only marked at {at:?}"
                );
                reveal(window, "code-session-list", "code-session-two", cx);
                assert!(
                    window.try_find("code-session-soup").is_none(),
                    "no other project's agent in the list at {at:?}"
                );
                reveal(window, "code-session-list", project_row(RECIPES), cx);
                window.click(project_row(RECIPES), cx);
            });
            assert_eq!(
                take(&desk.commands),
                CodeCommand::ChooseProject {
                    folder: RECIPES.into()
                }
            );
            desk.deliver(chosen(RECIPES), cx);
            desk.drain();
            desk.draw(cx, |window, cx| {
                for _ in 0..3 {
                    window.render_frame(cx);
                }
                assert_eq!(
                    window.find("code-agents-project").label(),
                    Some("Showing project recipes. Choose another project"),
                    "{at:?}"
                );
                for hidden in ["one", "two"] {
                    assert!(
                        window.try_find(pane(hidden)).is_none()
                            && window
                                .try_find(format!("code-agent-row-{hidden}"))
                                .is_none(),
                        "{hidden} is another project's at {at:?}"
                    );
                }
                assert_eq!(
                    window.find("code-agents-summary").label(),
                    Some("1 needs you")
                );
            });
        }
    }
}

#[gpui_kit::test]
fn opening_another_projects_agent_brings_its_project_to_the_front(cx: &mut TestAppContext) {
    let desk = two_projects(cx, SIZES[2]);
    desk.deliver(chosen(RECIPES), cx);
    desk.drain();
    desk.draw(cx, |window, cx| {
        open_list(window, cx);
        reveal(window, "code-session-list", "code-session-soup", cx);
        assert!(window.try_find("code-session-one").is_none());
    });
    // What the runtime answers when the bell's Open asks for agent one.
    desk.deliver(
        CodeEvent::Opened(numbered(1, "one", "Fix the login page", Some("claude"))),
        cx,
    );
    desk.drain();
    desk.draw(cx, |window, cx| {
        open_list(window, cx);
        reveal(window, "code-session-list", "code-session-one", cx);
        assert!(window.try_find("code-session-soup").is_none());
        assert_eq!(
            window.find(project_row(PROJECT)).label(),
            Some("Project garden, showing")
        );
    });
}

#[gpui_kit::test]
fn a_project_without_agents_offers_to_start_one(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = two_projects(cx, at);
        desk.deliver(chosen("/projects/blog"), cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            show_all(window, cx);
            // At 200% in the smallest window the words are taller than the page and
            // scroll; being on the page is what counts.
            assert_eq!(
                window.find("code-agents-empty-words").label(),
                Some(
                    "No agents in blog yet. Press New agent and say what you want done; it starts working here."
                ),
                "{at:?}"
            );
            for hidden in ["one", "two", "soup"] {
                assert!(window.try_find(pane(hidden)).is_none(), "{hidden} at {at:?}");
            }
            open_list(window, cx);
            reveal(window, "code-session-list", "code-rail-start-agent", cx);
            window.click("code-rail-start-agent", cx);
            window.render_frame(cx);
            assert!(
                window.try_find("code-agents-empty-words").is_none(),
                "New agent opened at {at:?}"
            );
        });
    }
}
