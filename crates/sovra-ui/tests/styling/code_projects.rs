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

/// The Sessions page shows `shown` and not `hidden`, a session of another project.
fn only_session(window: &mut gpui_kit::Window, shown: &str, hidden: &str, cx: &mut gpui_kit::App) {
    show_sessions(window, cx);
    reveal(
        window,
        "code-agents",
        format!("code-overview-row-{shown}"),
        cx,
    );
    assert!(
        window
            .try_find(format!("code-overview-row-{hidden}"))
            .is_none(),
        "{hidden} is another project's"
    );
}

fn chosen(folder: &str) -> CodeEvent {
    CodeEvent::Projects(ProjectChoice {
        chosen: Some(folder.into()),
        hidden: Vec::new(),
        ..Default::default()
    })
}

#[gpui_kit::test]
fn the_list_holds_projects_only_and_marks_another_that_waits(cx: &mut TestAppContext) {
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
                    "another project's session is only marked at {at:?}"
                );
                for id in ["one", "two", "soup"] {
                    assert!(
                        window.try_find(format!("code-session-{id}")).is_none(),
                        "sessions are on the Sessions page, not among projects, at {at:?}"
                    );
                }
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
    desk.draw(cx, |window, cx| only_session(window, "soup", "one", cx));
    // What the runtime answers when the bell's Open asks for agent one.
    desk.deliver(
        CodeEvent::Opened(numbered(1, "one", "Fix the login page", Some("claude"))),
        cx,
    );
    desk.drain();
    desk.draw(cx, |window, cx| {
        open_list(window, cx);
        assert_eq!(
            window.find(project_row(PROJECT)).label(),
            Some("Project garden, showing")
        );
        only_session(window, "one", "soup", cx);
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
                    "No sessions in blog yet. Press New session and say what you want done; it starts working here."
                ),
                "{at:?}"
            );
            for hidden in ["one", "two", "soup"] {
                assert!(window.try_find(pane(hidden)).is_none(), "{hidden} at {at:?}");
            }
            reveal(window, "code-agents", "code-agents-new", cx);
            window.click("code-agents-new", cx);
            window.render_frame(cx);
            assert!(
                window.try_find("code-agents-empty-words").is_none(),
                "New session opened at {at:?}"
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
            show_sessions(window, cx);
            for id in ["one", "two", "soup"] {
                let row = format!("code-overview-row-{id}");
                reveal(window, "code-agents", row.clone(), cx);
                assert!(window.find(row).visible(), "{id}, {at:?}");
            }
            open_list(window, cx);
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
        desk.draw(cx, |window, cx| only_session(window, "soup", "one", cx));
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
    desk.draw(cx, |window, cx| only_session(window, "soup", "one", cx));
}

#[path = "code_projects/git_map.rs"]
mod git_map_tests;

/// What sessions are called, and what Refresh says.
#[path = "code_projects/names.rs"]
mod names;

/// The edges between the panes.
#[path = "code_projects/columns.rs"]
mod columns;

/// What **Open** on a paired phone brings in front.
#[path = "code_projects/phone_open.rs"]
mod phone_open;

#[gpui_kit::test]
fn git_tab_follows_the_project_and_filters_local_branches(cx: &mut TestAppContext) {
    use sovra_core::code::git_map::{Report, Repository};
    for at in SIZES {
        let desk = two_projects(cx, at);
        desk.deliver(from_terminals(), cx);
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
            "main\0abc\0\0\0\0\0First\nother\0def\0\0\0\0\0Second\n",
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
                    Some("Open session Fix the login page")
                );
                assert!(window.try_find("code-git-agent-soup").is_none());
                assert!(window.try_find("code-terminal-git-claude-42").is_some());
                assert!(window.try_find("code-terminal-git-grok-37").is_none());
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
            "main\0abc\0\0\0\0\0First\nfeature/alerts\0def\0\0\0\0\0Add alerts\n",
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
            assert!(window.try_find("code-git-merge-1").is_none());
            reveal(window, "code-git-scroll", "code-git-branch-1", cx);
            window.click("code-git-branch-1", cx);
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
        report.commit_preview = vec![git_map::Commit {
            id: report.tip.clone(),
            parents: vec![report.head.clone()],
            author: "Maya".into(),
            date: "2026-12-25".into(),
            subject: "Remind me when to water".into(),
        }];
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
            reveal(window, "code-git-review-scroll", "git-review-commit-0", cx);
            assert_eq!(
                window.find("git-review-commit-0").label(),
                Some("bbbbbbbb · Remind me when to water")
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

#[path = "code_projects/provider_sessions.rs"]
mod provider_sessions;

fn choose_provider(window: &mut gpui_kit::Window, name: &str, cx: &mut gpui_kit::App) {
    let id = format!("code-provider-{name}");
    reveal(window, "code-agents", id.clone(), cx);
    window.click(id, cx);
    window.render_frame(cx);
}

fn from_terminals() -> CodeEvent {
    use sovra_core::code::terminal_agents::{Agent, Approval, Provider, Setup, Snapshot};

    CodeEvent::TerminalAgents(std::sync::Arc::new(Snapshot {
        agents: vec![
            Agent {
                id: "claude-42".into(),
                pid: 42,
                provider: Provider::Claude,
                project: PROJECT.into(),
                folder: PROJECT.into(),
                terminal: Some("pts/5".into()),
                branch: Some("main".into()),
                connected: true,
                approvals: vec![Approval {
                    id: "step-1".into(),
                    tool: "Bash".into(),
                    detail: "cargo test\u{202E}".into(),
                }],
                ..Agent::default()
            },
            Agent {
                id: "grok-37".into(),
                pid: 37,
                provider: Provider::Grok,
                project: RECIPES.into(),
                folder: RECIPES.into(),
                branch: Some("summer".into()),
                ..Agent::default()
            },
        ],
        setup: vec![Setup {
            provider: Provider::Claude,
            enabled: false,
        }],
        ..Snapshot::default()
    }))
}

#[gpui_kit::test]
fn terminal_agents_are_scoped_to_the_project_and_answer_the_exact_step(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let desk = two_projects(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.deliver(from_terminals(), cx);
            desk.drain();
            desk.draw(cx, |window, cx| {
                show_overview(window, cx);
                assert!(window.try_find("code-terminal-row-grok-37").is_none());
                assert!(
                    window
                        .find("code-agents-summary")
                        .label()
                        .unwrap()
                        .contains("1 needs you")
                );
                choose_provider(window, "Claude Code", cx);
                reveal(window, "code-agents", "code-terminal-row-claude-42", cx);
                window.click("code-terminal-row-claude-42", cx);
                reveal(window, "code-agents", "code-terminal-detail-step-1", cx);
                assert_eq!(
                    window.find("code-terminal-detail-step-1").label(),
                    Some("cargo test\\u{202E}")
                );
                let action = if mode == ThemeMode::Light {
                    "code-terminal-allow-step-1"
                } else {
                    "code-terminal-deny-step-1"
                };
                reveal(window, "code-agents", action, cx);
                window.click(action, cx);
                window.render_frame(cx);
                assert!(window.try_find(action).is_none());
            });
            assert_eq!(
                take(&desk.commands),
                CodeCommand::ViewTerminalSession {
                    agent: Some("claude-42".into())
                }
            );
            assert_eq!(
                take(&desk.commands),
                CodeCommand::TerminalDecision {
                    agent: "claude-42".into(),
                    request: "step-1".into(),
                    allow: mode == ThemeMode::Light,
                }
            );
            desk.deliver(chosen(RECIPES), cx);
            desk.draw(cx, |window, cx| {
                choose_provider(window, "Grok", cx);
                reveal(window, "code-agents", "code-terminal-row-grok-37", cx);
                assert!(window.try_find("code-terminal-row-claude-42").is_none());
                assert!(window.try_find("code-terminal-allow-step-1").is_none());
            });
        }
    }
}

#[gpui_kit::test]
fn connections_explain_where_to_answer_when_no_terminal_setup_is_available(
    cx: &mut TestAppContext,
) {
    let desk = two_projects(cx, SIZES[2]);
    desk.draw(cx, |window, cx| {
        show_overview(window, cx);
        reveal(window, "code-agents", "code-terminal-settings", cx);
        window.click("code-terminal-settings", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("code-terminal-approval-hint").label(),
            Some("If you started a helper in a terminal, review its requests there.")
        );
        assert!(
            window
                .try_find("code-terminal-configure-Antigravity")
                .is_none()
        );
    });
}

#[gpui_kit::test]
fn terminal_approval_setup_requires_confirmation_and_can_be_cancelled(cx: &mut TestAppContext) {
    use sovra_core::code::terminal_agents::Provider;
    let desk = two_projects(cx, SIZES[1]);
    desk.deliver(from_terminals(), cx);
    desk.draw(cx, |window, cx| {
        show_overview(window, cx);
        reveal(window, "code-agents", "code-terminal-settings", cx);
        window.click("code-terminal-settings", cx);
        reveal(window, "code-agents", "code-terminal-configure-Claude", cx);
        assert!(
            window
                .find("code-terminal-approval-hint")
                .label()
                .unwrap()
                .starts_with("Choose which helpers")
        );
        window.click("code-terminal-configure-Claude", cx);
        reveal(window, "code-agents", "code-terminal-configure-cancel", cx);
        window.click("code-terminal-configure-cancel", cx);
    });
    assert!(
        !desk
            .drain()
            .iter()
            .any(|c| matches!(c, Command::Code(CodeCommand::TerminalSetup { .. })))
    );
    desk.draw(cx, |window, cx| {
        reveal(window, "code-agents", "code-terminal-configure-Claude", cx);
        window.click("code-terminal-configure-Claude", cx);
        reveal(window, "code-agents", "code-terminal-configure-confirm", cx);
        window.click("code-terminal-configure-confirm", cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::TerminalSetup {
            provider: Provider::Claude,
            enable: true
        }
    );
    let CodeEvent::TerminalAgents(mut terminals) = from_terminals() else {
        unreachable!()
    };
    std::sync::Arc::make_mut(&mut terminals).message = Some("Connection saved.".into());
    desk.deliver(CodeEvent::TerminalAgents(terminals), cx);
    desk.draw(cx, |window, cx| {
        reveal(window, "code-agents", "code-terminal-message", cx);
        reveal(window, "code-agents", "code-terminal-settings", cx);
        window.click("code-terminal-settings", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-terminal-message").is_none());
        choose_provider(window, "Claude Code", cx);
        reveal(window, "code-agents", "code-terminal-row-claude-42", cx);
    });
}

#[gpui_kit::test]
fn project_counts_include_saved_sessions_once_per_team(cx: &mut TestAppContext) {
    use sovra_core::code::terminal_agents::{Agent, Provider, Snapshot};
    let desk = desk_with(
        cx,
        SIZES[2],
        &[
            numbered(1, "one", "Water the garden", None),
            CodeSessionSummary {
                number: None,
                archived: true,
                ..in_recipes(2, "old", "Last year's menu")
            },
        ],
    );
    desk.deliver(chosen(RECIPES), cx);
    let saved = |id: &str, project: &str| Agent {
        id: id.into(),
        session_id: Some(id.into()),
        provider: Provider::OpenCode,
        project: project.into(),
        folder: project.into(),
        saved: true,
        ..Agent::default()
    };
    let sessions = Snapshot {
        agents: vec![
            saved("soup", RECIPES),
            Agent {
                parent_session_id: Some("soup".into()),
                is_subagent: true,
                ..saved("ingredients", RECIPES)
            },
            saved("rain", PROJECT),
        ],
        ..Snapshot::default()
    };
    desk.deliver(CodeEvent::TerminalAgents(std::sync::Arc::new(sessions)), cx);
    desk.drain();
    desk.draw(cx, |window, cx| {
        open_list(window, cx);
        reveal(window, "code-session-list", "code-all-projects", cx);
        assert_eq!(
            window.find("code-all-projects").label(),
            Some("Show all projects, 3 sessions · 2 saved")
        );
        reveal(window, "code-session-list", project_row(RECIPES), cx);
        assert_eq!(
            window.find(project_row(RECIPES)).label(),
            Some("Project recipes, showing, 1 saved")
        );
        earlier_row(window, project_row(PROJECT), cx);
        assert_eq!(
            window.find(project_row(PROJECT)).label(),
            Some("Show project garden, 2 sessions · 1 saved")
        );
    });
}

#[gpui_kit::test]
fn saved_and_live_sessions_share_the_native_overview(cx: &mut TestAppContext) {
    use sovra_core::code::terminal_agents::{Agent, Provider};
    let desk = two_projects(cx, SIZES[2]);
    let CodeEvent::TerminalAgents(mut view) = from_terminals() else {
        unreachable!()
    };
    std::sync::Arc::make_mut(&mut view).agents.push(Agent {
        id: "saved-1".into(),
        title: Some("Fix the weather widget".into()),
        summary: Some("Reviewed the forecast".into()),
        provider: Provider::OpenCode,
        saved: true,
        project: PROJECT.into(),
        folder: PROJECT.into(),
        ..Agent::default()
    });
    std::sync::Arc::make_mut(&mut view).agents.push(Agent {
        id: "input".into(),
        provider: Provider::Antigravity,
        activity: Some("Waiting for input".into()),
        project: PROJECT.into(),
        folder: PROJECT.into(),
        ..Agent::default()
    });
    desk.deliver(CodeEvent::TerminalAgents(view), cx);
    desk.drain();
    desk.draw(cx, |window, cx| {
        show_overview(window, cx);
        assert!(window.try_find("code-provider-Claude Code").is_some());
        assert!(window.try_find("code-provider-OpenCode").is_some());
        window.click("code-providers-all", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-overview-row-one").is_some());
        assert!(window.try_find("code-terminal-row-claude-42").is_some());
        window.click("code-overview-filter-Needs you", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-overview-row-one").is_none());
        assert!(
            window
                .find("code-terminal-row-input")
                .label()
                .unwrap()
                .contains("Waiting for input")
        );
        window.click("code-overview-filter-Saved", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-terminal-row-claude-42").is_none());
        let saved = "code-terminal-row-saved-1";
        assert!(
            window
                .find(saved)
                .label()
                .unwrap()
                .contains("Fix the weather widget")
        );
        window.click(saved, cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("code-private-session-title").label(),
            Some("Fix the weather widget")
        );
        assert!(window.try_find("code-provider-dashboard").is_none());
        window.click("code-session-back", cx);
        window.render_frame(cx);
        assert!(window.try_find(saved).is_some());
        assert!(window.try_find("code-terminal-row-claude-42").is_none());
        window.click("code-overview-all-projects", cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::ViewTerminalSession {
            agent: Some("saved-1".into())
        }
    );
    assert_eq!(
        take(&desk.commands),
        CodeCommand::ViewTerminalSession { agent: None }
    );
    assert_eq!(take(&desk.commands), CodeCommand::ShowAllProjects);
}

#[gpui_kit::test]
fn terminal_requests_and_private_session_details_stay_out_of_phone_window_control(
    cx: &mut TestAppContext,
) {
    use crate::remote_control::{pair, request};
    use sovra_core::{development::UiRequest, remote_control::ErrorCode};

    let desk = two_projects(cx, SIZES[2]);
    desk.deliver(from_terminals(), cx);
    desk.deliver(chosen(RECIPES), cx);
    desk.draw(cx, show_overview);
    pair(cx, &desk.events);
    assert!(
        request(
            cx,
            &desk.events,
            &desk.commands,
            None,
            UiRequest::Inspect {}
        )
        .is_ok()
    );
    desk.draw(cx, |window, cx| window.click("code-agents-needing", cx));
    assert_eq!(
        take(&desk.commands),
        CodeCommand::ChooseProject {
            folder: PROJECT.into()
        }
    );
    desk.deliver(chosen(PROJECT), cx);
    desk.draw(cx, |window, cx| {
        reveal(window, "code-agents", "code-terminal-detail-step-1", cx);
    });
    let protected = |cx: &mut TestAppContext| {
        for operation in [UiRequest::Inspect {}, UiRequest::Screenshot {}] {
            let failure = request(cx, &desk.events, &desk.commands, None, operation).unwrap_err();
            assert_eq!(failure.code, ErrorCode::InvalidRequest);
        }
    };
    protected(cx);
    let CodeEvent::TerminalAgents(mut view) = from_terminals() else {
        unreachable!()
    };
    let agent = &mut std::sync::Arc::make_mut(&mut view).agents[0];
    agent.approvals.clear();
    agent.title = Some("Private project".to_owned());
    desk.deliver(CodeEvent::TerminalAgents(view), cx);
    desk.draw(cx, gpui_kit::test::TestWindowExt::render_frame);
    protected(cx);
    desk.deliver(CodeEvent::TerminalAgents(std::sync::Arc::default()), cx);
    desk.draw(cx, |window, _| {
        assert!(window.try_find("code-provider-dashboard").is_none());
        assert!(window.try_find("code-terminal-row-claude-42").is_none());
    });
    assert!(
        request(
            cx,
            &desk.events,
            &desk.commands,
            None,
            UiRequest::Inspect {}
        )
        .is_ok()
    );
}

#[gpui_kit::test]
fn opening_a_managed_row_goes_straight_to_the_conversation(cx: &mut TestAppContext) {
    let desk = two_projects(cx, SIZES[2]);
    desk.drain();
    desk.draw(cx, |window, cx| {
        show_overview(window, cx);
        choose_provider(window, "Codex", cx);
        window.click("code-overview-row-two", cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::Resume {
            session_id: "two".into()
        }
    );
}

#[gpui_kit::test]
fn a_session_opens_its_team_and_messages_only_the_selected_recipient(cx: &mut TestAppContext) {
    use sovra_core::code::terminal_agents::{
        Agent, Conversation, Entry, Message, Provider, Snapshot,
    };
    use std::sync::Arc;
    let desk = two_projects(cx, SIZES[2]);
    let conversation = Conversation {
        entries: vec![Entry {
            role: "Codex".into(),
            text: "Your forecast is ready".into(),
        }],
        help: "It goes to this session.".into(),
        send_label: Some("Queue message".into()),
        ..Conversation::default()
    };
    let root = Agent {
        provider: Provider::Codex,
        id: "main".into(),
        session_id: Some("thread".into()),
        project: PROJECT.into(),
        folder: PROJECT.into(),
        title: Some("Weather app".into()),
        conversation: Some(Arc::new(conversation)),
        ..Agent::default()
    };
    let child = Agent {
        id: "helper".into(),
        session_id: Some("child".into()),
        parent_session_id: Some("thread".into()),
        is_subagent: true,
        title: Some("Review icons".into()),
        activity: Some("Waiting for input".into()),
        conversation: Some(Arc::new(Conversation {
            help: "Ask the main session.".into(),
            ..Conversation::default()
        })),
        ..root.clone()
    };
    let mut view = Snapshot {
        agents: vec![root, child],
        ..Snapshot::default()
    };
    desk.deliver(CodeEvent::TerminalAgents(Arc::new(view.clone())), cx);
    desk.drain();
    desk.draw(cx, |window, cx| {
        show_overview(window, cx);
        window.click("code-overview-filter-Needs you", cx);
        window.render_frame(cx);
        let row = "code-terminal-row-main";
        assert!(window.find(row).label().unwrap().contains("1 subagent"));
        assert!(window.try_find("code-terminal-row-helper").is_none());
        window.click(row, cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("code-private-session-title").label(),
            Some("Review icons")
        );
        assert!(window.try_find("code-private-session-send").is_none());
        assert!(
            window
                .find("code-private-session-member-helper")
                .label()
                .unwrap()
                .contains("Review icons")
        );
        window.click("code-private-session-member-main", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("code-private-session-message-0").label(),
            Some("Codex. Your forecast is ready")
        );
        window.click("code-private-session-draft", cx);
        window.input("Check the wind", cx);
        window.render_frame(cx);
        window.click("code-private-session-send", cx);
    });
    for id in ["helper", "main"] {
        assert_eq!(
            take(&desk.commands),
            CodeCommand::ViewTerminalSession {
                agent: Some(id.into())
            }
        );
    }
    let sent = CodeCommand::MessageTerminalSession {
        agent: "main".into(),
        text: Message("Check the wind".into()),
    };
    assert_eq!(take(&desk.commands), sent);
    Arc::make_mut(view.agents[0].conversation.as_mut().unwrap()).notice = Some("Try again".into());
    desk.deliver(CodeEvent::TerminalAgents(Arc::new(view.clone())), cx);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-private-session-notice").label(),
            Some("Try again")
        );
        window.click("code-private-session-send", cx);
    });
    assert_eq!(take(&desk.commands), sent);
    Arc::make_mut(view.agents[0].conversation.as_mut().unwrap()).delivered =
        Some("Check the wind".into());
    desk.deliver(CodeEvent::TerminalAgents(Arc::new(view)), cx);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-private-session-send").disabled(),
            Some(true)
        );
    });
}
