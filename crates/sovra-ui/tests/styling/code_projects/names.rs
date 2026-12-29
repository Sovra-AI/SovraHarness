//! A session's name: over its conversation, in the list of sessions and at its
//! start, for sessions started here and for ones of other programs. And what the
//! Refresh button says it did.
use super::*;
use sovra_core::code::terminal_agents::{Name, Search};

/// Types `words` over the name in the box.
fn rename_to(window: &mut gpui_kit::Window, words: &str, cx: &mut gpui_kit::App) {
    window.render_frame(cx);
    // The box has the keyboard at once; what was there is replaced.
    window.press(
        if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        },
        cx,
    );
    window.input(words, cx);
}

#[gpui_kit::test]
fn a_session_shows_its_name_and_is_renamed_over_its_conversation(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let desk = two_projects(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            let short = at == SIZES[3];
            desk.draw(cx, |window, cx| {
                window.render_frame(cx);
                if short {
                    // No room for a line more there: the name is under More.
                    assert!(window.try_find("code-session-heading").is_none());
                    super::super::super::code_workspace::open_more(window, cx);
                    reveal(window, "code-strip-scroll", "code-rename", cx);
                    window.click("code-rename", cx);
                    return;
                }
                let heading = window.find("code-session-heading");
                assert_eq!(heading.label(), Some("Fix the login page"), "{at:?}");
                assert!(heading.visible(), "{at:?}");
                window.click("code-heading-rename", cx);
            });
            desk.drain();
            desk.draw(cx, |window, cx| {
                rename_to(window, "Login on phones", cx);
                window.press("enter", cx);
            });
            assert_eq!(
                take(&desk.commands),
                CodeCommand::Rename {
                    session_id: "one".into(),
                    title: "Login on phones".into(),
                },
                "{at:?}"
            );
            desk.deliver(
                CodeEvent::Renamed {
                    session_id: "one".into(),
                    title: "Login on phones".into(),
                },
                cx,
            );
            desk.draw(cx, |window, cx| {
                window.render_frame(cx);
                assert!(window.try_find("code-session-name").is_none(), "{at:?}");
                if !short {
                    assert_eq!(
                        window.find("code-session-heading").label(),
                        Some("Login on phones")
                    );
                }
            });
        }
    }
}

#[gpui_kit::test]
fn a_session_is_renamed_from_the_list_and_escape_keeps_its_name(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = two_projects(cx, at);
        desk.draw(cx, |window, cx| {
            show_sessions(window, cx);
            reveal(window, "code-agents", "code-session-rename-two", cx);
            assert_eq!(
                window.find("code-session-rename-two").label(),
                Some("Rename Write the tests")
            );
            window.click("code-session-rename-two", cx);
        });
        desk.drain();
        desk.draw(cx, |window, cx| {
            rename_to(window, "Something else", cx);
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("code-session-name").is_none(), "{at:?}");
            reveal(window, "code-agents", "code-session-rename-two", cx);
            window.click("code-session-rename-two", cx);
        });
        assert!(
            !desk
                .drain()
                .iter()
                .any(|command| matches!(command, Command::Code(CodeCommand::Rename { .. }))),
            "Esc changes nothing at {at:?}"
        );
        desk.draw(cx, |window, cx| {
            rename_to(window, "Tests for the shop", cx);
            reveal(window, "code-agents", "code-save-name", cx);
            window.click("code-save-name", cx);
        });
        assert_eq!(
            take(&desk.commands),
            CodeCommand::Rename {
                session_id: "two".into(),
                title: "Tests for the shop".into(),
            },
            "the row's own session, not the open one, at {at:?}"
        );
    }
}

#[gpui_kit::test]
fn a_session_of_another_program_gets_a_name_of_the_persons_own(cx: &mut TestAppContext) {
    let CodeEvent::TerminalAgents(view) = from_terminals() else {
        unreachable!()
    };
    for at in SIZES {
        let desk = two_projects(cx, at);
        let mut view = view.clone();
        // Without the program's own id for it there is nothing to keep a name by.
        desk.deliver(CodeEvent::TerminalAgents(view.clone()), cx);
        desk.draw(cx, |window, cx| {
            show_sessions(window, cx);
            reveal(window, "code-agents", "code-terminal-row-claude-42", cx);
            assert!(window.try_find("code-session-rename-claude-42").is_none());
        });
        std::sync::Arc::make_mut(&mut view).agents[0].session_id = Some("aa-1".into());
        desk.deliver(CodeEvent::TerminalAgents(view.clone()), cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            reveal(window, "code-agents", "code-session-rename-claude-42", cx);
            window.click("code-session-rename-claude-42", cx);
        });
        desk.draw(cx, |window, cx| {
            rename_to(window, "Watering plan", cx);
            window.press("enter", cx);
        });
        assert_eq!(
            take(&desk.commands),
            CodeCommand::NameTerminalSession {
                agent: "claude-42".into(),
                name: Name("Watering plan".into()),
            }
        );
        std::sync::Arc::make_mut(&mut view).agents[0].name = Some("Watering plan".into());
        desk.deliver(CodeEvent::TerminalAgents(view), cx);
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            reveal(window, "code-agents", "code-terminal-row-claude-42", cx);
            assert!(
                window
                    .find("code-terminal-row-claude-42")
                    .label()
                    .is_some_and(|label| label.starts_with("Open Watering plan.")),
                "{at:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn a_new_session_starts_with_the_name_it_was_given(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = two_projects(cx, at);
        desk.draw(cx, |window, cx| {
            show_all(window, cx);
            reveal(window, "code-agents", "code-agents-new", cx);
            window.click("code-agents-new", cx);
        });
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            reveal(window, "code-new-agent", "code-new-agent-prompt", cx);
            window.click("code-new-agent-prompt", cx);
            window.input("Add a page with opening hours", cx);
            reveal(window, "code-new-agent", "code-new-agent-name", cx);
            window.click("code-new-agent-name", cx);
            window.input("Opening hours", cx);
        });
        desk.drain();
        desk.draw(cx, |window, cx| window.press("enter", cx));
        let CodeCommand::StartAgent(start) = take(&desk.commands) else {
            panic!("the session starts at {at:?}");
        };
        assert_eq!(start.name.as_deref(), Some("Opening hours"));
        assert_eq!(start.title(), "Opening hours");
        // It opens under that name, and the page is ready for another.
        desk.deliver(
            CodeEvent::Opened(numbered(4, "four", "Opening hours", None)),
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find("code-new-agent-title").is_none(),
                "the new session is in front at {at:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn refresh_says_that_it_looks_and_what_it_found(cx: &mut TestAppContext) {
    let CodeEvent::TerminalAgents(mut view) = from_terminals() else {
        unreachable!()
    };
    for at in SIZES {
        let desk = two_projects(cx, at);
        let mut show = |search: Search, desk: &Desk, cx: &mut TestAppContext| {
            std::sync::Arc::make_mut(&mut view).search = search;
            desk.deliver(CodeEvent::TerminalAgents(view.clone()), cx);
        };
        show(Search::Idle, &desk, cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            show_overview(window, cx);
            assert!(window.try_find("code-terminal-search").is_none());
            reveal(window, "code-agents", "code-terminal-refresh", cx);
            window.click("code-terminal-refresh", cx);
        });
        assert_eq!(take(&desk.commands), CodeCommand::RefreshTerminalAgents);
        show(Search::Looking, &desk, cx);
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            reveal(window, "code-agents", "code-terminal-search", cx);
            assert_eq!(
                window.find("code-terminal-search").label(),
                Some("Looking for sessions…"),
                "{at:?}"
            );
            // Pressed again while it looks: nothing more is asked for.
            window.click("code-terminal-refresh", cx);
        });
        assert!(
            !desk.drain().iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::RefreshTerminalAgents)
            ))
        );
        show(Search::Done { found: 2, new: 0 }, &desk, cx);
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            reveal(window, "code-agents", "code-terminal-search", cx);
            assert_eq!(
                window.find("code-terminal-search").label(),
                Some("Up to date. Nothing new; 2 sessions from other apps."),
                "{at:?}"
            );
        });
    }
}
