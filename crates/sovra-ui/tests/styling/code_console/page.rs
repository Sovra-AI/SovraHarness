//! The full-page terminal is local to each project, even before its first session.

use super::*;
use sovra_core::{
    code::{console::project_key, projects::ProjectChoice},
    terminal::{HostOs, HostSystem, ShellKind, TerminalEvent, TerminalPolicy},
};

fn chosen(folder: &str) -> CodeEvent {
    CodeEvent::Projects(ProjectChoice {
        chosen: Some(folder.to_owned()),
        known: vec![folder.to_owned()],
        ..Default::default()
    })
}

fn shell_screen(session_id: &str, console: u32) -> CodeEvent {
    let mut screen = screen(0, 0);
    screen.shell = "fish".into();
    CodeEvent::Console {
        session_id: session_id.into(),
        console,
        screen: Some(screen),
    }
}

fn click(window: gpui_kit::AnyWindowHandle, id: &'static str, cx: &mut TestAppContext) {
    cx.update_window(window, |_, window, cx| {
        for _ in 0..3 {
            window.render_frame(cx);
        }
        window.click(id, cx);
    })
    .expect("the project terminal window stays open");
    settle(cx);
}

#[gpui_kit::test]
fn looking_back_keeps_the_same_terminal_size(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = desk(cx, true);
    let project = "/projects/garden";
    let key = project_key(project);
    deliver(&events, chosen(project), cx);
    click(window, "code-terminal-tab", cx);
    assert!(opened(&commands));
    let bounds = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            for _ in 0..3 {
                window.render_frame(cx);
            }
            window.find("code-console").bounds()
        })
        .unwrap()
    };
    deliver(&events, shell_screen(&key, 1), cx);
    let before = bounds(cx);
    deliver(
        &events,
        CodeEvent::Console {
            session_id: key.clone(),
            console: 1,
            screen: Some(screen(70, 11)),
        },
        cx,
    );
    assert_eq!(bounds(cx), before, "looking back must not resize the shell");
    click(window, "code-console-newest", cx);
    assert!(matches!(
        take(&commands, "back to newest"),
        CodeCommand::ConsoleScroll { session_id, console: 1, lines } if session_id == key && lines < -70
    ));
}

#[gpui_kit::test]
fn terminal_uses_host_and_registered_folder_without_creating_a_session(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = desk(cx, true);
    let project = "/projects/garden";
    let key = project_key(project);
    events
        .send_blocking(sovra_core::Event::Terminal(TerminalEvent::Ready {
            host: HostSystem {
                os: HostOs::Linux,
                os_version: "Ubuntu 24.04".into(),
                arch: "aarch64".into(),
                shell: ShellKind::Bash,
                shell_path: "/bin/bash".into(),
                working_dir: "/unrelated".into(),
            },
            policy: TerminalPolicy::default(),
        }))
        .unwrap();
    deliver(&events, chosen(project), cx);
    click(window, "code-terminal-tab", cx);
    assert!(matches!(
        take(&commands, "opening folder"),
        CodeCommand::ConsoleOpen { session_id, console: 1, .. } if session_id == key
    ));
    deliver(&events, shell_screen(&key, 1), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let label = window
            .find("code-terminal-context")
            .label()
            .unwrap()
            .to_owned();
        for word in ["fish", "Ubuntu 24.04", "aarch64", project] {
            assert!(label.contains(word), "{label}");
        }
        assert!(!label.contains("bash") && !label.contains("/unrelated"));
        window.press("a", cx);
    })
    .unwrap();
    settle(cx);
    assert!(matches!(
        take(&commands, "typing straight away"),
        CodeCommand::ConsoleInput { session_id, console: 1, data } if session_id == key && data == "a"
    ));
    click(window, "code-console-add", cx);
    assert!(matches!(
        take(&commands, "another tab"),
        CodeCommand::ConsoleOpen { session_id, console: 2, .. } if session_id == key
    ));
    deliver(&events, shell_screen(&key, 2), cx);
    click(window, "code-agents-open", cx);
    click(window, "code-terminal-tab", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("b", cx);
    })
    .unwrap();
    settle(cx);
    assert!(matches!(
        take(&commands, "returning to the second tab without ending or spawning a shell"),
        CodeCommand::ConsoleInput { session_id, console: 2, data } if session_id == key && data == "b"
    ));
    click(window, "code-console-end", cx);
    click(window, "code-terminal-cancel", cx);
    click(window, "code-console-end", cx);
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            sovra_core::Command::Code(CodeCommand::ConsoleClose { .. })
        ))
    );
    click(window, "code-terminal-confirm", cx);
    assert!(matches!(
        take(&commands, "confirmed end"),
        CodeCommand::ConsoleClose { session_id, console: 2 } if session_id == key
    ));
    deliver(
        &events,
        CodeEvent::Console {
            session_id: key.clone(),
            console: 2,
            screen: None,
        },
        cx,
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("code-console-tabs").is_none());
        window.press("c", cx);
    })
    .unwrap();
    settle(cx);
    assert!(matches!(
        take(&commands, "remaining terminal has focus"),
        CodeCommand::ConsoleInput { session_id, console: 1, data } if session_id == key && data == "c"
    ));
}

#[gpui_kit::test]
fn from_a_conversation_terminal_opens_that_worktree_and_can_switch_to_root(
    cx: &mut TestAppContext,
) {
    let (window, _shell, commands, events) = desk(cx, true);
    let mut work = session();
    let root = work.folder.clone();
    work.project = Some(root.clone());
    work.folder = "/worktrees/garden/mobile".into();
    work.worktree_root = Some("/worktrees/garden".into());
    deliver(&events, CodeEvent::Opened(work.clone()), cx);
    click(window, "code-terminal-tab", cx);
    assert!(matches!(
        take(&commands, "own checkout"),
        CodeCommand::ConsoleOpen { session_id, .. } if session_id == work.id
    ));
    // Under the session first; the whole page on request, and back again.
    click(window, "code-console-full", cx);
    click(window, "code-terminal-back", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("code-private-terminal-page").is_none());
        assert!(window.find("code-console-panel").visible());
        assert!(window.find("code-composer").visible());
    })
    .unwrap();
    click(window, "code-console-full", cx);
    deliver(&events, shell_screen(&work.id, 1), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("code-terminal-context")
                .label()
                .unwrap()
                .contains(&work.folder)
        );
    })
    .unwrap();
    click(window, "code-terminal-location", cx);
    while commands.try_recv().is_ok() {}
    click(window, "code-terminal-root", cx);
    assert!(matches!(
        take(&commands, "project folder"),
        CodeCommand::ConsoleOpen { session_id, .. } if session_id == project_key(&root)
    ));
    deliver(&events, shell_screen(&project_key(&root), 1), cx);
    deliver(&events, chosen("/projects/books"), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("code-console").is_none());
        assert!(window.find("code-terminal-start").visible());
        window.press("x", cx);
    })
    .unwrap();
    settle(cx);
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            sovra_core::Command::Code(
                CodeCommand::ConsoleInput { .. } | CodeCommand::ConsoleOpen { .. }
            )
        ))
    );
}

#[gpui_kit::test]
fn all_projects_asks_before_starting_a_shell(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = desk(cx, false);
    deliver(
        &events,
        CodeEvent::Projects(ProjectChoice {
            everything: true,
            known: vec!["/projects/garden".into(), "/projects/books".into()],
            ..Default::default()
        }),
        cx,
    );
    // In a session its own terminal opens; the choice is for the page alone.
    click(window, "code-agents-open", cx);
    click(window, "code-terminal-tab", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("code-terminal-project-0").visible());
        assert!(window.find("code-terminal-project-1").visible());
        assert!(window.try_find("code-console").is_none());
    })
    .unwrap();
    assert!(!opened(&commands));
}

#[gpui_kit::test]
fn multiline_paste_waits_for_permission_if_the_shell_might_execute_it(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = desk(cx, true);
    let folder = "/projects/garden";
    let key = project_key(folder);
    deliver(&events, chosen(folder), cx);
    click(window, "code-terminal-tab", cx);
    deliver(&events, shell_screen(&key, 1), cx);
    while commands.try_recv().is_ok() {}
    for answer in ["code-terminal-cancel", "code-terminal-confirm"] {
        cx.update_window(window, |_, window, cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("one\ntwo".into()));
            window.render_frame(cx);
            window.click("code-console", cx);
            window.press("ctrl-shift-v", cx);
            window.render_frame(cx);
            assert!(
                window
                    .find("code-terminal-question")
                    .label()
                    .unwrap()
                    .contains("Paste")
            );
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("unrelated".into()));
        })
        .unwrap();
        settle(cx);
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                command,
                sovra_core::Command::Code(CodeCommand::ConsoleInput { .. })
            ))
        );
        click(window, answer, cx);
    }
    assert!(matches!(
        take(&commands, "only after confirming"),
        CodeCommand::ConsoleInput { session_id, data, .. } if session_id == key && data == "one\rtwo"
    ));
}

#[gpui_kit::test]
fn terminal_uses_the_space_available_in_both_themes(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        for (width, height, scale) in [
            (640., 420., 100),
            (640., 420., 200),
            (720., 510., 100),
            (2560., 1440., 100),
        ] {
            let (window, _shell, commands, events) = desk_of(cx, true, (width, height));
            cx.update_window(window, |_, window, cx| {
                Theme::change(mode, Some(window), cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            })
            .unwrap();
            let folder = "/projects/a long folder name that will need to fit the pane";
            deliver(&events, chosen(folder), cx);
            click(window, "code-terminal-tab", cx);
            assert!(opened(&commands));
            deliver(&events, shell_screen(&project_key(folder), 1), cx);
            cx.update_window(window, |_, window, cx| {
                for _ in 0..3 {
                    window.render_frame(cx);
                }
                let pane = window.find("code-private-terminal-page").bounds();
                for control in [
                    "code-terminal-location",
                    "code-console-add",
                    "code-console-end",
                    "code-terminal-context",
                    "code-console",
                ] {
                    let bounds = window.find(control).bounds();
                    assert!(
                        bounds.left() >= pane.left() - px(1.)
                            && bounds.right() <= pane.right() + px(1.),
                        "{mode:?} {width}x{height} at {scale}%: {control} {bounds:?} in {pane:?}"
                    );
                }
                if (width - 720.).abs() < 1. {
                    assert_eq!(
                        window.find("code-terminal-tab").bounds().top(),
                        window.find("code-new-agent-open").bounds().top(),
                        "the last shortcut should fit beside Terminal",
                    );
                }
                if width > 2000. {
                    let shell = window.find("code-console").bounds();
                    assert!(
                        shell.size.height > pane.size.height / 2.,
                        "{shell:?} in {pane:?}"
                    );
                }
                window.remove_window();
            })
            .unwrap();
            settle(cx);
        }
    }
}

#[gpui_kit::test]
fn an_ended_shell_keeps_its_output_and_only_restarts_on_request(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = desk(cx, true);
    let folder = "/projects/garden";
    let key = project_key(folder);
    deliver(&events, chosen(folder), cx);
    click(window, "code-terminal-tab", cx);
    assert!(opened(&commands));
    let mut finished = screen(0, 0);
    finished.ended = Some("Shell exited.".into());
    deliver(
        &events,
        CodeEvent::Console {
            session_id: key,
            console: 1,
            screen: Some(finished),
        },
        cx,
    );
    click(window, "code-agents-open", cx);
    click(window, "code-terminal-tab", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("code-console")
                .label()
                .unwrap()
                .contains("garden::beds")
        );
        assert_eq!(
            window.find("code-console-ended").label(),
            Some("Shell exited.")
        );
        assert!(window.find("code-console-again").visible());
        window.press("x", cx);
    })
    .unwrap();
    settle(cx);
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            sovra_core::Command::Code(
                CodeCommand::ConsoleInput { .. } | CodeCommand::ConsoleOpen { .. }
            )
        ))
    );
    click(window, "code-console-again", cx);
    assert!(opened(&commands));
}

#[gpui_kit::test]
fn leaving_a_project_drops_its_terminal_confirmation(cx: &mut TestAppContext) {
    let (window, _shell, _commands, events) = desk(cx, true);
    let folder = "/projects/garden";
    deliver(&events, chosen(folder), cx);
    click(window, "code-terminal-tab", cx);
    deliver(&events, shell_screen(&project_key(folder), 1), cx);
    click(window, "code-console-end", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("code-terminal-question").is_some());
    })
    .unwrap();
    deliver(&events, chosen("/projects/recipes"), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("code-terminal-start").is_some());
    })
    .unwrap();
    deliver(&events, chosen(folder), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("code-console").is_some());
        assert!(window.try_find("code-terminal-question").is_none());
    })
    .unwrap();
}
