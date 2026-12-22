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
        ..Default::default()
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
                earlier_row(window, project_row(RECIPES), cx);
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
                earlier_row(window, project_row(RECIPES), cx);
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

#[gpui_kit::test]
fn all_projects_keeps_agents_without_goals_and_switching_back_filters_them(
    cx: &mut TestAppContext,
) {
    for at in SIZES {
        let desk = two_projects(cx, at);
        desk.draw(cx, |window, cx| {
            open_list(window, cx);
            reveal(window, "code-session-list", "code-all-projects", cx);
            window.click("code-all-projects", cx);
        });
        assert_eq!(take(&desk.commands), CodeCommand::ShowAllProjects);
        desk.deliver(
            CodeEvent::Projects(ProjectChoice {
                chosen: Some(PROJECT.into()),
                everything: true,
                ..Default::default()
            }),
            cx,
        );
        desk.drain();
        desk.draw(cx, |window, cx| {
            open_list(window, cx);
            for id in ["code-session-one", "code-session-two", "code-session-soup"] {
                earlier_row(window, id, cx);
                assert!(window.find(id).visible(), "{id}, {at:?}");
            }
            earlier_row(window, project_row(RECIPES), cx);
            window.click(project_row(RECIPES), cx);
        });
        assert_eq!(
            take(&desk.commands),
            CodeCommand::ChooseProject {
                folder: RECIPES.into()
            }
        );
        desk.deliver(chosen(RECIPES), cx);
        desk.draw(cx, |window, cx| {
            open_list(window, cx);
            reveal(window, "code-session-list", "code-session-soup", cx);
            assert!(window.try_find("code-session-one").is_none());
        });
    }
}

#[gpui_kit::test]
fn an_agent_waiting_in_another_project_can_be_reached_without_showing_everyone(
    cx: &mut TestAppContext,
) {
    let desk = two_projects(cx, SIZES[2]);
    desk.starts("soup", cx);
    desk.asks("soup", step("c1", "Run the oven: make bake"), cx);
    desk.drain();
    desk.draw(cx, show_all);
    desk.draw(cx, |window, cx| {
        assert!(window.try_find(pane("soup")).is_none());
        window.click("code-agents-needing", cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::Resume {
            session_id: "soup".into()
        }
    );
    desk.deliver(
        CodeEvent::Opened(in_recipes(3, "soup", "Add a soup page")),
        cx,
    );
    desk.draw(cx, |window, cx| {
        open_list(window, cx);
        reveal(window, "code-session-list", "code-session-soup", cx);
        assert!(window.try_find("code-session-one").is_none());
    });
}

#[gpui_kit::test]
fn git_tab_follows_the_project_and_filters_local_branches(cx: &mut TestAppContext) {
    use sovra_core::code::git_map::{Report, Repository};
    for at in SIZES {
        let desk = two_projects(cx, at);
        desk.draw(cx, |window, cx| {
            window.click("code-git-map", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("code-git-heading").label(),
                Some("Git · garden"),
                "{at:?}"
            );
        });
        let CodeCommand::GitMap { project, request } = take(&desk.commands) else {
            panic!("expected a request for the project's branches")
        };
        assert_eq!(project, PROJECT);
        let repo = Repository::parse(
            PROJECT,
            "worktree /projects/garden\0HEAD abc\0branch refs/heads/main\0\0",
            "main\0abc\0\0\0First\nother\0def\0\0\0Second\n",
        )
        .unwrap();
        desk.deliver(
            CodeEvent::GitMap(std::sync::Arc::new(Report {
                project,
                request,
                result: Ok(Some(repo)),
            })),
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            reveal(window, "code-git-scroll", "code-git-summary", cx);
            assert_eq!(
                window.find("code-git-summary").label(),
                Some("1 worktree · 2 local branches"),
                "{at:?}"
            );
            if at == SIZES[2] {
                assert_eq!(
                    window.find("code-git-agent-one").label(),
                    Some("Open agent Fix the login page")
                );
                assert!(window.try_find("code-git-agent-soup").is_none());
                window.click("code-git-filter-other", cx);
                window.render_frame(cx);
                assert!(window.try_find("code-git-branch-0").is_none());
                window.click("code-git-branch-1", cx);
                window.render_frame(cx);
                assert_eq!(window.find("code-git-tip-1").label(), Some("def · Second"));
            }
        });
        desk.drain();
        desk.deliver(chosen(RECIPES), cx);
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-git-tip-1").is_none());
            assert_eq!(
                window.find("code-git-heading").label(),
                Some("Git · recipes")
            );
        });
        assert!(
            matches!(take(&desk.commands),CodeCommand::GitMap {project, ..} if project == RECIPES)
        );
    }
}

#[gpui_kit::test]
fn git_review_waits_for_approval_and_preserves_the_exact_branches_at_every_size(
    cx: &mut TestAppContext,
) {
    use sovra_core::code::{
        git_map,
        integration::{Action, Phase, Report},
    };
    for at in SIZES {
        let desk = two_projects(cx, at);
        desk.draw(cx, |window, cx| {
            window.click("code-git-map", cx);
            window.render_frame(cx);
        });
        let CodeCommand::GitMap { project, request } = take(&desk.commands) else {
            panic!("expected branch list")
        };
        let repo = git_map::Repository::parse(
            PROJECT,
            "worktree /projects/garden\0HEAD abc\0branch refs/heads/main\0\0",
            "main\0abc\0\0\0First\nfeature/alerts\0def\0\0\0Add alerts\n",
        )
        .unwrap();
        desk.deliver(
            CodeEvent::GitMap(std::sync::Arc::new(git_map::Report {
                project,
                request,
                result: Ok(Some(repo)),
            })),
            cx,
        );
        desk.draw(cx, |window, cx| {
            reveal(window, "code-git-scroll", "code-git-merge-1", cx);
            window.click("code-git-merge-1", cx);
            window.render_frame(cx);
            assert!(window.try_find("git-review-approve").is_none());
        });
        let CodeCommand::Integrate(preview) = take(&desk.commands) else {
            panic!("expected a preview")
        };
        assert_eq!(preview.action, Action::Preview);
        assert_eq!(preview.source, "feature/alerts");
        let mut report = Report::start(&preview);
        report.target = "main".into();
        report.head = "a".repeat(40);
        report.tip = "b".repeat(40);
        report.commits = 1;
        report.files = vec!["alerts.md".into()];
        report.finish(Phase::Ready, "Check the changes");
        desk.deliver(
            CodeEvent::Integration(std::sync::Arc::new(report.clone())),
            cx,
        );
        desk.draw(cx, |window, cx| {
            reveal(window, "code-git-review-scroll", "git-review-route", cx);
            assert_eq!(
                window.find("git-review-route").label(),
                Some("feature/alerts  →  main")
            );
            reveal(window, "code-git-review-scroll", "git-review-approve", cx);
            window.click("git-review-approve", cx);
            window.render_frame(cx);
            assert!(window.try_find("git-review-approve").is_none());
        });
        let CodeCommand::Integrate(merge) = take(&desk.commands) else {
            panic!("expected one merge")
        };
        assert!(merge.reviewed(Some(&report)));
        assert_eq!(merge.action, Action::Merge);
        let mut progress = Report::start(&merge);
        progress.step("Combining changes");
        desk.deliver(CodeEvent::Integration(std::sync::Arc::new(progress)), cx);
        desk.draw(cx, |window, cx| {
            reveal(window, "code-git-review-scroll", "git-review-status", cx);
            assert_eq!(
                window.find("git-review-status").label(),
                Some("Combining changes")
            );
        });
        let mut done = Report::start(&merge);
        done.finish(Phase::Done, "Merged into main");
        desk.deliver(CodeEvent::Integration(std::sync::Arc::new(done)), cx);
        desk.draw(cx, |window, cx| {
            reveal(window, "code-git-review-scroll", "git-review-status", cx);
            assert_eq!(
                window.find("git-review-status").label(),
                Some("Merged into main")
            );
            reveal(window, "code-git-review-scroll", "git-review-back", cx);
            window.click("git-review-back", cx);
            window.render_frame(cx);
            assert!(window.try_find("git-review-approve").is_none());
        });
    }
}
