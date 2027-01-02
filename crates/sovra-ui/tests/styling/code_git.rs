//! The Code session's git strip fits every window and sends real git commands.

use super::code_workspace::{deliver, reveal, take};
use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use sovra_core::{
    NavTab,
    code::{CodeCommand, CodeEvent, CodeSessionSummary, GitStatus, PermissionMode},
    models::InterfaceScale,
};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

fn session() -> CodeSessionSummary {
    CodeSessionSummary {
        feature: None,
        last_active: None,
        number: None,
        thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
        engine: None,
        agent: None,
        id: "g".into(),
        title: "Fix the calendar".into(),
        folder: "/projects/garden".into(),
        mode: PermissionMode::Manual,
        model: None,
        draft: String::new(),
        archived: false,
        device: None,
        language: None,
        worktree_root: None,
        project: None,
        surface: sovra_core::code::Surface::Transcript,
    }
}

/// A long branch, tracking counts and more files than the strip lists.
fn status() -> GitStatus {
    let mut output = format!(
        "# branch.oid {}\0# branch.head feature/{}\0# branch.upstream origin/main\0# branch.ab +2 -1\0",
        "a".repeat(40),
        "a-very-long-branch-name-".repeat(4)
    );
    for i in 0..60 {
        output.push_str("? src/components/deeply/nested/folder/file");
        output.push_str(&i.to_string());
        output.push_str(".rs\0");
    }
    GitStatus::parse(&output)
}

#[gpui_kit::test]
fn git_strip_commits_and_starts_worktrees_at_every_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                Theme::change(mode, None, cx);
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(0, window, cx);
                    shell.select_tab(NavTab::Code, cx);
                    shell
                });
                Root::new(shell, window, cx)
            });
            assert_eq!(take(&commands), CodeCommand::Load);
            deliver(
                &events,
                CodeEvent::Loaded {
                    sessions: vec![session()],
                    sandboxed: false,
                },
                cx,
            );
            assert_eq!(
                take(&commands),
                CodeCommand::Resume {
                    session_id: "g".into()
                }
            );
            deliver(&events, CodeEvent::Opened(session()), cx);
            deliver(
                &events,
                CodeEvent::Git {
                    session_id: "g".into(),
                    status: Some(status()),
                },
                cx,
            );
            let pane = "code-strip-scroll";
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                super::code_workspace::open_more(window, cx);
                // Location is visible even with the advanced actions closed.
                let location = window.find("code-agent-location");
                let location = location.label().unwrap_or_default();
                assert!(location.contains("/projects/garden"));
                assert!(location.contains("feature/a-very-long-branch-name-"));
                assert!(location.contains("60 unsaved files"));
                assert!(window.try_find("code-git-branch").is_none());
                assert_eq!(
                    window.find("code-git-files").label(),
                    Some("60 files changed since the last save. Show which")
                );
                reveal(window, pane, "code-git-files", cx);
                window.click("code-git-files", cx);
                window.render_frame(cx);
                // The list scrolls inside itself; at 200% it can be taller than the pane.
                let list = window.find("code-git-file-list").bounds();
                let bounds = window.find(pane).bounds();
                assert!(list.left() >= bounds.left() && list.right() <= bounds.right());
                reveal(window, pane, "code-git-commit", cx);
                window.click("code-git-commit", cx);
                reveal(window, pane, "code-git-message", cx);
                window.click("code-git-message", cx);
                window.input("Fix the calendar", cx);
                reveal(window, pane, "code-git-commit-submit", cx);
                window.click("code-git-commit-submit", cx);
            })
            .unwrap();
            assert_eq!(
                take(&commands),
                CodeCommand::GitCommit {
                    session_id: "g".into(),
                    message: "Fix the calendar".into()
                }
            );
            deliver(
                &events,
                CodeEvent::GitFailed {
                    session_id: "g".into(),
                    message: "Author identity unknown. Set user.name and user.email.".into(),
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, pane, "code-git-error", cx);
                // Trying something separately names the try in plain words.
                reveal(window, pane, "code-git-try", cx);
                window.click("code-git-try", cx);
                reveal(window, pane, "code-git-try-name", cx);
                window.click("code-git-try-name", cx);
                window.input("New colours!", cx);
                reveal(window, pane, "code-git-try-submit", cx);
                window.click("code-git-try-submit", cx);
            })
            .unwrap();
            assert_eq!(
                take(&commands),
                CodeCommand::GitSwitch {
                    session_id: "g".into(),
                    branch: "new-colours".into(),
                    create: true,
                }
            );
            cx.update_window(window.into(), |_, window, cx| {
                super::code_workspace::open_advanced(window, pane, cx);
                reveal(window, pane, "code-git-branch", cx);
                assert_eq!(
                    window.find("code-git-tracking").label(),
                    Some("Tracking origin/main · 2 ahead · 1 behind")
                );
                assert!(
                    window.try_find("code-git-remove").is_none(),
                    "only Sovra-made worktrees can be removed"
                );
                reveal(window, pane, "code-git-worktree", cx);
                window.click("code-git-worktree", cx);
                reveal(window, pane, "code-git-worktree-name", cx);
                window.click("code-git-worktree-name", cx);
                window.input("feat/side", cx);
                reveal(window, pane, "code-git-create-worktree", cx);
                window.click("code-git-create-worktree", cx);
            })
            .unwrap();
            assert_eq!(
                take(&commands),
                CodeCommand::NewWorktree {
                    session_id: "g".into(),
                    branch: "feat/side".into()
                }
            );
            deliver(
                &events,
                CodeEvent::Git {
                    session_id: "g".into(),
                    status: None,
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, pane, "code-git-none", cx);
                assert!(window.try_find("code-git-error").is_none());
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn removing_a_worktree_asks_first(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Code, cx);
            shell
        });
        Root::new(shell, window, cx)
    });
    let mut side = session();
    side.folder = "/custom/workspaces/feat-side".into();
    side.worktree_root = Some(side.folder.clone());
    assert_eq!(take(&commands), CodeCommand::Load);
    deliver(
        &events,
        CodeEvent::Loaded {
            sessions: vec![side.clone()],
            sandboxed: false,
        },
        cx,
    );
    assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
    deliver(&events, CodeEvent::Opened(side), cx);
    deliver(
        &events,
        CodeEvent::Git {
            session_id: "g".into(),
            status: Some(status()),
        },
        cx,
    );
    let pane = "code-strip-scroll";
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        super::code_workspace::open_advanced(window, pane, cx);
        reveal(window, pane, "code-git-remove", cx);
        window.click("code-git-remove", cx);
        reveal(window, pane, "code-git-remove-cancel", cx);
        window.click("code-git-remove-cancel", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-git-remove-prompt").is_none());
    })
    .unwrap();
    // Only the Files pane's own listing request may be waiting.
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).all(|command| matches!(
            command,
            sovra_core::Command::Code(CodeCommand::ListFolder { .. })
        )),
        "cancelling sends nothing"
    );
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, pane, "code-git-remove", cx);
        window.click("code-git-remove", cx);
        reveal(window, pane, "code-git-remove-confirm", cx);
        window.click("code-git-remove-confirm", cx);
    })
    .unwrap();
    assert_eq!(
        take(&commands),
        CodeCommand::RemoveWorktree {
            session_id: "g".into()
        }
    );

    // Parallel sessions: the list shows which one is working, and on which branch.
    deliver(
        &events,
        CodeEvent::TurnStarted {
            session_id: "g".into(),
            prompt: "Fix the calendar".into(),
        },
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("code-agents-open", cx);
        reveal(window, "code-agents", "code-overview-row-g", cx);
        assert!(
            window
                .find("code-overview-row-g")
                .label()
                .is_some_and(|label| label.starts_with("Open Fix the calendar. Working."))
        );
    })
    .unwrap();
}
