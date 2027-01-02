//! Native Code controls exercise real input and asynchronous acknowledgements.

use super::knowledge_profile::settle;
use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, ScrollDelta, TestAppContext, point, px, size};
use sovra_core::{
    Command, Event, NavTab,
    code::{
        CallKind, CallState, CodeAnswer, CodeCall, CodeCommand, CodeEvent, CodeSessionSummary,
        FileChange, PermissionMode,
    },
    models::{InterfaceScale, ModelKey},
};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

pub(super) fn take(commands: &async_channel::Receiver<Command>) -> CodeCommand {
    std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|command| match command {
            // The Files pane asks for the project folder on its own when a session
            // opens; tests about other controls look past that.
            Command::Code(CodeCommand::ListFolder { .. }) => None,
            // Sending empties the saved copy of the box as well; the pane tests
            // in `code_agents` check that.
            Command::Code(CodeCommand::SaveDraft { draft, .. }) if draft.is_empty() => None,
            Command::Code(command) => Some(command),
            _ => None,
        })
        .expect("Code command")
}

/// Every Files-pane command sent so far, in order.
fn take_files(commands: &async_channel::Receiver<Command>) -> Vec<CodeCommand> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::Code(
                command @ (CodeCommand::ListFolder { .. }
                | CodeCommand::OpenFile { .. }
                | CodeCommand::CloseFile { .. }
                | CodeCommand::SaveFile { .. }
                | CodeCommand::FindFiles { .. }),
            ) => Some(command),
            _ => None,
        })
        .collect()
}

/// Opens the More strip (name, model, thinking, git) when it isn't open yet.
pub(super) fn open_more(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    if window.try_find("code-more-panel").is_none() {
        window.click("code-more", cx);
        window.render_frame(cx);
    }
}

/// Opens More's Advanced part, which starts closed, when it isn't open yet.
pub(super) fn open_advanced(
    window: &mut gpui_kit::Window,
    pane: &'static str,
    cx: &mut gpui_kit::App,
) {
    open_more(window, cx);
    if window.try_find("code-more-advanced-part").is_none() {
        reveal(window, pane, "code-more-advanced", cx);
        window.click("code-more-advanced", cx);
        window.render_frame(cx);
    }
}

/// Shows the list of agents when it isn't docked already.
pub(super) fn open_list(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    if window.try_find("code-session-list").is_none() {
        window.click("code-toggle-sessions", cx);
        window.render_frame(cx);
    }
}

pub(super) fn deliver(
    events: &async_channel::Sender<Event>,
    event: CodeEvent,
    cx: &mut TestAppContext,
) {
    events
        .send_blocking(Event::Code(event))
        .expect("Code view still receives events");
    settle(cx);
}

fn session(id: &str) -> CodeSessionSummary {
    CodeSessionSummary {
        feature: None,
        last_active: None,
        number: None,
        thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
        engine: None,
        agent: None,
        id: id.into(),
        title: format!(
            "Improve the website for our community garden · {}",
            "long name ".repeat(12)
        ),
        folder: format!(
            "/projects/community/{}/website",
            "long-folder-name/".repeat(20)
        ),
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

pub(super) fn reveal(
    window: &mut gpui_kit::Window,
    pane: &'static str,
    id: impl Into<gpui_kit::ElementId>,
    cx: &mut gpui_kit::App,
) {
    let id: gpui_kit::ElementId = id.into();
    let mut read_top = false;
    for _ in 0..200 {
        window.render_frame(cx);
        let bounds = window.find(pane).bounds();
        if let Some(element) = window.try_find(id.clone()) {
            let target = element.bounds();
            assert!(
                target.left() >= bounds.left() - px(1.)
                    && target.right() <= bounds.right() + px(1.),
                "{id:?} exceeds its pane: {target:?} vs {bounds:?}"
            );
            // At large text sizes a long prompt may need more than one screen.
            // Check both ends in order so a clipped last line still fails.
            if target.size.height > bounds.size.height && element.visible() {
                if target.top() >= bounds.top() && target.top() < bounds.bottom() {
                    read_top = true;
                }
                if read_top {
                    if target.bottom() <= bounds.bottom() && target.bottom() > bounds.top() {
                        return;
                    }
                    let down = (target.bottom() - bounds.bottom()).min(bounds.size.height / 2.);
                    window.scroll(pane, ScrollDelta::Pixels(point(px(0.), -down)), cx);
                    continue;
                }
            }
            if element.visible()
                && target.top() >= bounds.top()
                && target.bottom() <= bounds.bottom()
            {
                return;
            }
            // Scroll by exactly what is missing: fixed steps never settle when the
            // control is almost as tall as the pane (large text in a short window).
            if target.top() < bounds.top() {
                let up = (bounds.top() - target.top()).max(px(1.));
                window.scroll(pane, ScrollDelta::Pixels(point(px(0.), up)), cx);
                continue;
            }
            let down = (target.bottom() - bounds.bottom()).max(px(1.));
            window.scroll(pane, ScrollDelta::Pixels(point(px(0.), -down)), cx);
            continue;
        }
        window.scroll(pane, ScrollDelta::Pixels(point(px(0.), px(-32.))), cx);
    }
    let seen = window
        .try_find(id.clone())
        .map(|element| (element.bounds(), element.visible()));
    panic!(
        "{id:?} could not be reached in {pane}: target={seen:?} pane={:?} window={:?}",
        window.find(pane).bounds(),
        window.viewport_size()
    );
}

#[gpui_kit::test]
fn code_folder_picker_rename_and_sessions_work_at_every_size(cx: &mut TestAppContext) {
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
                    sessions: Vec::new(),
                    sandboxed: false,
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                reveal(window, "code-workspace-scroll", "code-start-project", cx);
                window.click("code-start-project", cx);
            })
            .unwrap();
            assert!(cx.did_prompt_for_paths());
            cx.simulate_path_prompt_response(|options| {
                assert!(options.directories && !options.files && !options.multiple);
                None
            });
            settle(cx);
            assert!(
                commands.try_recv().is_err(),
                "cancelling must leave the workspace intact"
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                reveal(window, "code-workspace-scroll", "code-start-project", cx);
                window.click("code-start-project", cx);
            })
            .unwrap();
            cx.simulate_path_prompt_response(|_| Some(vec!["/test/project".into()]));
            settle(cx);
            assert_eq!(
                take(&commands),
                CodeCommand::Open {
                    folder: "/test/project".into()
                }
            );
            let mut saved = session("one");
            deliver(&events, CodeEvent::Opened(saved.clone()), cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click("code-project-path", cx);
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text().unwrap(),
                    saved.folder
                );
                // Everything a beginner never needs sits behind More.
                assert!(window.try_find("code-rename").is_none());
                open_more(window, cx);
                reveal(window, "code-strip-scroll", "code-rename", cx);
                window.click("code-rename", cx);
                reveal(window, "code-strip-scroll", "code-session-name", cx);
                window.click("code-session-name", cx);
                window.press(
                    if cfg!(target_os = "macos") {
                        "cmd-a"
                    } else {
                        "ctrl-a"
                    },
                    cx,
                );
                window.input("Fix the calendar", cx);
                window.press("enter", cx);
            })
            .unwrap();
            let rename = CodeCommand::Rename {
                session_id: saved.id.clone(),
                title: "Fix the calendar".into(),
            };
            assert_eq!(take(&commands), rename);
            deliver(
                &events,
                CodeEvent::Error("Could not save this session.".into()),
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click("code-retry", cx);
                window.render_frame(cx);
                assert!(window.try_find("code-retry").is_none());
            })
            .unwrap();
            assert_eq!(take(&commands), rename);
            saved.title = "Fix the calendar".into();
            deliver(
                &events,
                CodeEvent::Renamed {
                    session_id: saved.id.clone(),
                    title: saved.title.clone(),
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                open_more(window, cx);
                reveal(window, "code-strip-scroll", "code-archive", cx);
                window.click("code-archive", cx);
            })
            .unwrap();
            assert_eq!(
                take(&commands),
                CodeCommand::Archive {
                    session_id: saved.id.clone()
                }
            );
            deliver(
                &events,
                CodeEvent::Archived {
                    session_id: saved.id.clone(),
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                open_list(window, cx);
                window.click("code-agents-open", cx);
                reveal(window, "code-agents", "code-overview-row-one", cx);
                assert!(
                    window
                        .find("code-overview-row-one")
                        .label()
                        .is_some_and(|label| label.contains("Archived"))
                );
                window.click("code-overview-row-one", cx);
            })
            .unwrap();
            assert_eq!(
                take(&commands),
                CodeCommand::Resume {
                    session_id: saved.id.clone()
                }
            );
            deliver(&events, CodeEvent::Opened(saved), cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                // In a narrow window the list gives way to what was chosen in it.
                assert_eq!(
                    window.try_find("code-session-list").is_some(),
                    width >= 2000.
                );
                open_more(window, cx);
                reveal(window, "code-strip-scroll", "code-model", cx);
                assert!(
                    window.try_find("code-mode").is_none(),
                    "the mode is chosen beside the message box, not twice"
                );
                reveal(window, "code-composer", "code-mode-chip", cx);
                open_advanced(window, "code-strip-scroll", cx);
                reveal(window, "code-strip-scroll", "code-copy-draft", cx);
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn late_draft_acknowledgements_preserve_newer_text_and_session_switching(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Code, cx);
            shell
        });
        Root::new(shell, window, cx)
    });
    assert_eq!(take(&commands), CodeCommand::Load);
    let mut a = session("a");
    a.title = "First task".into();
    let mut b = session("b");
    b.title = "Second task".into();
    b.draft = "Other task".into();
    deliver(
        &events,
        CodeEvent::Loaded {
            sessions: vec![a.clone(), b.clone()],
            sandboxed: false,
        },
        cx,
    );
    assert_eq!(
        take(&commands),
        CodeCommand::Resume {
            session_id: a.id.clone()
        }
    );
    deliver(&events, CodeEvent::Opened(a.clone()), cx);
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, "code-composer", "code-draft", cx);
        window.click("code-draft", cx);
        window.input("First", cx);
    })
    .unwrap();
    // Separate updates, like real keystrokes: a change event carries no text, so
    // edits made in one update would both be read back as the final value.
    cx.update_window(window.into(), |_, window, cx| {
        window.input(" and newer", cx);
    })
    .unwrap();
    assert_eq!(
        take(&commands),
        CodeCommand::SaveDraft {
            session_id: a.id.clone(),
            draft: "First".into()
        }
    );
    assert_eq!(
        take(&commands),
        CodeCommand::SaveDraft {
            session_id: a.id.clone(),
            draft: "First and newer".into()
        }
    );
    deliver(
        &events,
        CodeEvent::DraftSaved {
            session_id: a.id.clone(),
            draft: "First".into(),
        },
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-draft-status").label(),
            Some("Saving draft")
        );
        open_more(window, cx);
        open_advanced(window, "code-strip-scroll", cx);
        reveal(window, "code-strip-scroll", "code-copy-draft", cx);
        window.click("code-copy-draft", cx);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "First and newer"
        );
    })
    .unwrap();
    deliver(
        &events,
        CodeEvent::DraftFailed {
            session_id: a.id.clone(),
            message: "Disk full".into(),
        },
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-draft-status").label(),
            Some("Draft could not be saved")
        );
        window.click("code-agents-open", cx);
        reveal(window, "code-agents", "code-overview-row-b", cx);
        window.click("code-overview-row-b", cx);
    })
    .unwrap();
    assert_eq!(
        take(&commands),
        CodeCommand::Resume {
            session_id: b.id.clone()
        }
    );
    deliver(&events, CodeEvent::Opened(b), cx);
    cx.update_window(window.into(), |_, window, cx| {
        open_more(window, cx);
        open_advanced(window, "code-strip-scroll", cx);
        reveal(window, "code-strip-scroll", "code-copy-draft", cx);
        window.click("code-copy-draft", cx);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "Other task"
        );
        window.click("code-agents-open", cx);
        reveal(window, "code-agents", "code-overview-row-a", cx);
        window.click("code-overview-row-a", cx);
    })
    .unwrap();
    assert_eq!(
        take(&commands),
        CodeCommand::Resume {
            session_id: a.id.clone()
        }
    );
    a.draft = "First".into();
    deliver(&events, CodeEvent::Opened(a), cx);
    cx.update_window(window.into(), |_, window, cx| {
        open_more(window, cx);
        open_advanced(window, "code-strip-scroll", cx);
        reveal(window, "code-strip-scroll", "code-copy-draft", cx);
        window.click("code-copy-draft", cx);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "First and newer"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_turn_streams_asks_for_approval_and_can_be_stopped_at_every_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
        let mut s = session("t");
        s.title = "Garden site".into();
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![s.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        // The request is typed into the box and sent with the one button.
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-composer", "code-draft", cx);
            window.click("code-draft", cx);
            window.input("Explain how this project is organized.", cx);
            reveal(window, "code-composer", "code-send", cx);
            window.click("code-send", cx);
        })
        .unwrap();
        settle(cx);
        assert!(matches!(
            take(&commands),
            CodeCommand::Send { session_id, prompt } if session_id == s.id && prompt.starts_with("Explain")
        ));
        deliver(
            &events,
            CodeEvent::TurnStarted {
                session_id: s.id.clone(),
                prompt: "Explain this project".into(),
            },
            cx,
        );
        deliver(
            &events,
            CodeEvent::Delta {
                session_id: s.id.clone(),
                thinking: false,
                text: "I'll update the **greeting**.".into(),
            },
            cx,
        );
        deliver(
            &events,
            CodeEvent::Call {
                session_id: s.id.clone(),
                call: CodeCall {
                    request: None,
                    more_changes: Vec::new(),
                    call_id: "call-1".into(),
                    kind: CallKind::Change,
                    summary: "Edit src/lib.rs".into(),
                    state: CallState::Asking,
                    note: Some("Your permission mode asks before this.".into()),
                    output: String::new(),
                    change: Some(FileChange::between("src/lib.rs", Some("hello\n"), "hi\n")),
                },
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-workspace-scroll", "code-allow", cx);
            window.click("code-allow", cx);
        })
        .unwrap();
        assert_eq!(
            take(&commands),
            CodeCommand::Answer {
                session_id: s.id.clone(),
                call_id: "call-1".into(),
                answer: CodeAnswer::Allow,
            }
        );
        // The next card can be declined with a different instruction, or allowed for good.
        let asking = |call_id: &str, state: CallState| CodeEvent::Call {
            session_id: s.id.clone(),
            call: CodeCall {
                request: None,
                more_changes: Vec::new(),
                call_id: call_id.into(),
                kind: CallKind::Command,
                summary: "Run the tests: cargo test".into(),
                state,
                note: None,
                output: String::new(),
                change: None,
            },
        };
        deliver(
            &events,
            CodeEvent::Call {
                session_id: s.id.clone(),
                call: CodeCall {
                    request: None,
                    more_changes: Vec::new(),
                    call_id: "call-1".into(),
                    kind: CallKind::Change,
                    summary: "Edit src/lib.rs".into(),
                    state: CallState::Done,
                    note: None,
                    output: String::new(),
                    change: Some(FileChange::between("src/lib.rs", Some("hello\n"), "hi\n")),
                },
            },
            cx,
        );
        // The finished edit opens in the editor on its own.
        settle(cx);
        while commands.try_recv().is_ok() {}
        deliver(&events, asking("call-2", CallState::Asking), cx);
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-workspace-scroll", "code-more-choices", cx);
            window.click("code-more-choices", cx);
            window.render_frame(cx);
            reveal(window, "code-workspace-scroll", "code-instead", cx);
            window.click("code-instead", cx);
            window.input("Run only the unit tests", cx);
        })
        .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.press("enter", cx))
            .unwrap();
        assert_eq!(
            take(&commands),
            CodeCommand::Answer {
                session_id: s.id.clone(),
                call_id: "call-2".into(),
                answer: CodeAnswer::Instead("Run only the unit tests".into()),
            }
        );
        deliver(&events, asking("call-2", CallState::Declined), cx);
        deliver(&events, asking("call-3", CallState::Asking), cx);
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-workspace-scroll", "code-more-choices", cx);
            window.click("code-more-choices", cx);
            window.render_frame(cx);
            reveal(window, "code-workspace-scroll", "code-allow-always", cx);
            window.click("code-allow-always", cx);
        })
        .unwrap();
        assert_eq!(
            take(&commands),
            CodeCommand::Answer {
                session_id: s.id.clone(),
                call_id: "call-3".into(),
                answer: CodeAnswer::AllowAlways,
            }
        );
        deliver(&events, asking("call-3", CallState::Done), cx);
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-composer", "code-stop", cx);
            window.click("code-stop", cx);
        })
        .unwrap();
        assert_eq!(
            take(&commands),
            CodeCommand::Stop {
                session_id: s.id.clone()
            }
        );
        deliver(
            &events,
            CodeEvent::TurnEnded {
                session_id: s.id.clone(),
                error: Some("Stopped.".into()),
                undoable: true,
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-composer", "code-undo", cx);
            window.click("code-undo", cx);
        })
        .unwrap();
        assert_eq!(
            take(&commands),
            CodeCommand::Undo {
                session_id: s.id.clone()
            }
        );
        // Typing and pressing Enter sends the next request.
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-composer", "code-draft", cx);
            window.click("code-draft", cx);
            window.input("Add a test", cx);
        })
        .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.press("enter", cx))
            .unwrap();
        let sent = std::iter::from_fn(|| commands.try_recv().ok())
            .find_map(|command| match command {
                Command::Code(command @ CodeCommand::Send { .. }) => Some(command),
                _ => None,
            })
            .expect("Enter sends the draft");
        assert_eq!(
            sent,
            CodeCommand::Send {
                session_id: s.id.clone(),
                prompt: "Add a test".into()
            }
        );
    }
}

#[gpui_kit::test]
fn the_helpers_question_card_answers_and_skips_at_every_size(cx: &mut TestAppContext) {
    use sovra_core::code::question::{QuestionOption, QuestionPrompt, QuestionReply};

    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
        let s = session("q");
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![s.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        deliver(
            &events,
            CodeEvent::TurnStarted {
                session_id: s.id.clone(),
                prompt: "Set up a database".into(),
            },
            cx,
        );
        let ask = |call_id: &str| CodeEvent::Call {
            session_id: s.id.clone(),
            call: CodeCall {
                request: None,
                more_changes: Vec::new(),
                call_id: call_id.into(),
                kind: CallKind::Look,
                summary: "Ask: Database".into(),
                state: CallState::Running,
                note: None,
                output: String::new(),
                change: None,
            },
        };
        let card = |call_id: &str| CodeEvent::Question {
            session_id: s.id.clone(),
            call_id: call_id.into(),
            questions: Some(vec![QuestionPrompt {
                question: format!(
                    "Which database should the garden site use? {}",
                    "It keeps the plot sign-ups. ".repeat(8)
                ),
                header: "Database".into(),
                options: vec![
                    QuestionOption {
                        label: "SQLite (Recommended)".into(),
                        description: "One file, no server".into(),
                    },
                    QuestionOption {
                        label: "Postgres".into(),
                        description: "Matches production".into(),
                    },
                ],
                multiple: false,
            }]),
        };
        deliver(&events, ask("q-1"), cx);
        deliver(&events, card("q-1"), cx);
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-workspace-scroll", "code-question-0-1", cx);
            window.click("code-question-0-1", cx);
        })
        .unwrap();
        assert_eq!(
            take(&commands),
            CodeCommand::AnswerQuestion {
                session_id: s.id.clone(),
                call_id: "q-1".into(),
                reply: QuestionReply::Answered(vec![vec!["Postgres".into()]]),
            }
        );
        // A closed card leaves no buttons behind.
        deliver(
            &events,
            CodeEvent::Question {
                session_id: s.id.clone(),
                call_id: "q-1".into(),
                questions: None,
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-question-skip".to_owned()).is_none());
        })
        .unwrap();

        deliver(&events, ask("q-2"), cx);
        deliver(&events, card("q-2"), cx);
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-workspace-scroll", "code-question-skip", cx);
            window.click("code-question-skip", cx);
        })
        .unwrap();
        assert_eq!(
            take(&commands),
            CodeCommand::AnswerQuestion {
                session_id: s.id.clone(),
                call_id: "q-2".into(),
                reply: QuestionReply::Dismissed { note: None },
            }
        );
        let close = |call_id: &str| CodeEvent::Question {
            session_id: s.id.clone(),
            call_id: call_id.into(),
            questions: None,
        };
        deliver(&events, close("q-2"), cx);

        // A typed answer answers a lone question.
        deliver(&events, ask("q-3"), cx);
        deliver(&events, card("q-3"), cx);
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-workspace-scroll", "code-question-0-own", cx);
            window.click("code-question-0-own", cx);
            window.input("MySQL, it is already running", cx);
        })
        .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.press("enter", cx))
            .unwrap();
        assert_eq!(
            take(&commands),
            CodeCommand::AnswerQuestion {
                session_id: s.id.clone(),
                call_id: "q-3".into(),
                reply: QuestionReply::Answered(vec![vec!["MySQL, it is already running".into()]]),
            }
        );
        deliver(&events, close("q-3"), cx);

        // Several picks are gathered and sent together.
        deliver(&events, ask("q-4"), cx);
        deliver(
            &events,
            CodeEvent::Question {
                session_id: s.id.clone(),
                call_id: "q-4".into(),
                questions: Some(vec![QuestionPrompt {
                    question: "Which pages should the site have?".into(),
                    header: "Pages".into(),
                    options: ["Plots", "Sign-ups", "News"]
                        .into_iter()
                        .map(|label| QuestionOption {
                            label: label.into(),
                            description: String::new(),
                        })
                        .collect(),
                    multiple: true,
                }]),
            },
            cx,
        );
        for choice in [0, 2, 0, 1] {
            let id = format!("code-question-0-{choice}");
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "code-workspace-scroll", id.clone(), cx);
                window.click(id.clone(), cx);
            })
            .unwrap();
        }
        assert!(commands.try_recv().is_err(), "picking alone sends nothing");
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-workspace-scroll", "code-question-send", cx);
            window.click("code-question-send", cx);
        })
        .unwrap();
        assert_eq!(
            take(&commands),
            CodeCommand::AnswerQuestion {
                session_id: s.id.clone(),
                call_id: "q-4".into(),
                reply: QuestionReply::Answered(vec![vec!["Sign-ups".into(), "News".into()]]),
            }
        );
    }
}

#[gpui_kit::test]
fn deploy_and_the_board_show_only_for_a_board_project_at_every_size(cx: &mut TestAppContext) {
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
                    sessions: Vec::new(),
                    sandboxed: false,
                },
                cx,
            );
            // A project on this computer: the bar is Projects, Files, the name and More.
            let plain = session("plain");
            deliver(&events, CodeEvent::Opened(plain.clone()), cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.find("code-more").visible());
                if width >= 1600. {
                    assert!(window.find("code-new-agent-open").visible());
                    assert!(window.find("code-empty-title").visible());
                    assert!(window.find("code-empty-hint").visible());
                    // The conversation has the middle until a file is opened.
                    assert!(window.try_find("code-editor-empty").is_none());
                    assert!(window.find("code-workspace-scroll").visible());
                }
                assert!(window.try_find("code-deploy").is_none());
                assert!(window.try_find("code-target").is_none());
                assert!(window.try_find("code-connect").is_none());
                assert!(window.try_find("code-open-project").is_none());
                assert!(
                    window.try_find("code-example-0").is_none(),
                    "no suggestion chips"
                );
                assert!(
                    window.try_find("code-copy-draft").is_none(),
                    "no Copy draft in the box"
                );
            })
            .unwrap();
            // A project from a board plugin: where it runs, and one Deploy button.
            let mut board = session("board");
            board.device = Some(sovra_core::code::DeviceTarget {
                board: None,
                model: "raspberry-pi".into(),
                address: "pi@raspberrypi.local".into(),
            });
            deliver(&events, CodeEvent::Opened(board.clone()), cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.find("code-deploy").visible());
                window.click("code-target", cx);
                window.render_frame(cx);
                assert!(window.try_find("code-connect-panel").is_some());
                reveal(window, "code-strip-scroll", "code-device-address", cx);
                window.click("code-deploy", cx);
            })
            .unwrap();
            settle(cx);
            assert_eq!(
                take(&commands),
                CodeCommand::Deploy {
                    session_id: "board".into()
                }
            );
            // A new project goes straight to the start page from the list.
            cx.update_window(window.into(), |_, window, cx| {
                open_list(window, cx);
                window.click("code-new", cx);
                window.render_frame(cx);
                reveal(window, "code-workspace-scroll", "code-start-project", cx);
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn the_files_pane_opens_files_in_tabs_at_every_size(cx: &mut TestAppContext) {
    use sovra_core::code::FolderEntry;
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
                sessions: Vec::new(),
                sandboxed: false,
            },
            cx,
        );
        let s = session("f");
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        // The pane asks for the project folder as soon as the session opens.
        assert_eq!(
            take_files(&commands),
            [CodeCommand::ListFolder {
                session_id: "f".into(),
                path: String::new(),
            }]
        );
        let entry = |path: &str, is_folder: bool| FolderEntry {
            path: path.into(),
            is_folder,
        };
        deliver(
            &events,
            CodeEvent::Folder {
                session_id: "f".into(),
                path: String::new(),
                entries: vec![entry("src", true), entry("README.md", false)],
                truncated: false,
            },
            cx,
        );
        // A wide window shows the files beside the conversation; a narrow one offers
        // the Files button and opens them as an overlay. No manifest, no Run button yet.
        let wide = width >= 1600.;
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.try_find("code-files").is_some(), wide);
            assert!(window.try_find("code-run").is_none());
            if !wide {
                window.click("code-toggle-files", cx);
                window.render_frame(cx);
            }
            assert!(window.find("code-files-scroll").visible());
            reveal(window, "code-files-scroll", "code-file-src", cx);
            window.click("code-file-src", cx);
        })
        .unwrap();
        assert_eq!(
            take_files(&commands),
            [CodeCommand::ListFolder {
                session_id: "f".into(),
                path: "src".into(),
            }]
        );
        deliver(
            &events,
            CodeEvent::Folder {
                session_id: "f".into(),
                path: "src".into(),
                entries: vec![entry("src/main.rs", false)],
                truncated: false,
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-files-scroll", "code-file-src/main.rs", cx);
            window.click("code-file-src/main.rs", cx);
        })
        .unwrap();
        assert_eq!(
            take_files(&commands),
            [CodeCommand::OpenFile {
                session_id: "f".into(),
                path: "src/main.rs".into(),
            }]
        );
        deliver(
            &events,
            CodeEvent::FileOpened {
                session_id: "f".into(),
                path: "src/main.rs".into(),
                text: "fn main() {}\n".into(),
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("code-editor").visible());
            assert!(window.find("code-file-tab-src/main.rs").visible());
            if wide {
                assert!(
                    window.find("code-workspace-scroll").visible(),
                    "the conversation stays beside the file"
                );
            } else {
                assert!(
                    window.try_find("code-files").is_none(),
                    "the overlay gives way to the file"
                );
                assert!(window.find("code-show-chat").visible());
            }
            // The file is editable; Save appears once it differs from the disk.
            assert!(window.try_find("code-file-save").is_none());
            window.click("code-editor", cx);
            window.input("// hi ", cx);
        })
        .unwrap();
        settle(cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("code-file-save").visible());
            window.click("code-file-save", cx);
        })
        .unwrap();
        let saved = take_files(&commands);
        let [
            CodeCommand::SaveFile {
                session_id,
                path,
                expected,
                text,
            },
        ] = saved.as_slice()
        else {
            panic!("expected one save, got {saved:?}");
        };
        assert_eq!((session_id.as_str(), path.as_str()), ("f", "src/main.rs"));
        assert_eq!(
            expected, "fn main() {}\n",
            "a save is checked against the loaded file"
        );
        assert!(text.contains("// hi") && text.contains("fn main()"));
        deliver(
            &events,
            CodeEvent::FileSaved {
                session_id: "f".into(),
                path: "src/main.rs".into(),
                text: text.clone(),
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find("code-file-save").is_none(),
                "saved, so clean"
            );
            window.click("code-file-tab-close-src/main.rs", cx);
        })
        .unwrap();
        assert_eq!(
            take_files(&commands),
            [CodeCommand::CloseFile {
                session_id: "f".into(),
                path: "src/main.rs".into(),
            }]
        );
        deliver(
            &events,
            CodeEvent::FileClosed {
                session_id: "f".into(),
                path: "src/main.rs".into(),
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-editor").is_none());
            assert!(window.find("code-workspace-scroll").visible());
            // Finding a file by name.
            if window.try_find("code-files").is_none() {
                window.click("code-toggle-files", cx);
                window.render_frame(cx);
            }
            window.click("code-find-file", cx);
            window.input("main", cx);
        })
        .unwrap();
        settle(cx);
        assert_eq!(
            take_files(&commands).last(),
            Some(&CodeCommand::FindFiles {
                session_id: "f".into(),
                query: "main".into(),
            })
        );
        deliver(
            &events,
            CodeEvent::FilesFound {
                session_id: "f".into(),
                query: "main".into(),
                paths: vec!["src/main.rs".into()],
                truncated: false,
            },
            cx,
        );
        // A manifest in the project folder puts a Run button in the bar.
        deliver(
            &events,
            CodeEvent::Folder {
                session_id: "f".into(),
                path: String::new(),
                entries: vec![entry("src", true), entry("Cargo.toml", false)],
                truncated: false,
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("code-run", cx);
        })
        .unwrap();
        settle(cx);
        assert_eq!(
            take(&commands),
            CodeCommand::Run {
                session_id: "f".into()
            }
        );
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-files-scroll", "code-found-src/main.rs", cx);
            window.click("code-found-src/main.rs", cx);
        })
        .unwrap();
        assert_eq!(
            take_files(&commands),
            [CodeCommand::OpenFile {
                session_id: "f".into(),
                path: "src/main.rs".into(),
            }]
        );
    }
}

#[gpui_kit::test]
fn drawings_show_as_pictures_and_board_projects_have_pins_at_every_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
                sessions: Vec::new(),
                sandboxed: false,
            },
            cx,
        );
        let mut pi = session("pi");
        pi.device = Some(sovra_core::code::DeviceTarget {
            board: None,
            model: "raspberry-pi".into(),
            address: "pi@raspberrypi.local".into(),
        });
        deliver(&events, CodeEvent::Opened(pi.clone()), cx);
        let _ = take_files(&commands);
        deliver(
            &events,
            CodeEvent::Folder {
                session_id: "pi".into(),
                path: String::new(),
                entries: vec![sovra_core::code::FolderEntry {
                    path: "wiring.svg".into(),
                    is_folder: false,
                }],
                truncated: false,
            },
            cx,
        );
        // Board pins sit at the top of Files for a Pi project.
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            if window.try_find("code-files").is_none() {
                window.click("code-toggle-files", cx);
                window.render_frame(cx);
            }
            reveal(window, "code-files-scroll", "code-board-pins", cx);
            window.click("code-board-pins", cx);
            window.render_frame(cx);
            assert!(window.find("code-pins-pane").visible());
            // The map is taller than a short pane; one pin is what a person reaches.
            assert!(window.try_find("pi-pin-map-code-j8").is_some());
            reveal(window, "code-pins-scroll", "pi-pin-code-j8-1", cx);
            window.click("code-close-pins", cx);
            window.render_frame(cx);
            assert!(window.try_find("code-pins-pane").is_none());
            assert!(window.find("code-workspace-scroll").visible());
            // An SVG file opens as a picture, with its text one click away.
            if window.try_find("code-files").is_none() {
                window.click("code-toggle-files", cx);
                window.render_frame(cx);
            }
            reveal(window, "code-files-scroll", "code-file-wiring.svg", cx);
            window.click("code-file-wiring.svg", cx);
        })
        .unwrap();
        assert_eq!(
            take_files(&commands),
            [CodeCommand::OpenFile {
                session_id: "pi".into(),
                path: "wiring.svg".into(),
            }]
        );
        deliver(
            &events,
            CodeEvent::FileOpened {
                session_id: "pi".into(),
                path: "wiring.svg".into(),
                text: "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 40\"><text x=\"4\" y=\"20\">GPIO17 → LED</text></svg>".into(),
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("code-drawing").visible());
            assert!(window.try_find("code-editor").is_none());
            window.click("code-drawing-source", cx);
            window.render_frame(cx);
            assert!(window.find("code-editor").visible());
            assert!(window.try_find("code-drawing").is_none());
            window.click("code-drawing-source", cx);
            window.render_frame(cx);
            assert!(window.find("code-drawing").visible());
        })
        .unwrap();
        // A Markdown file reads as a page, with its text one click away.
        deliver(
            &events,
            CodeEvent::FileOpened {
                session_id: "pi".into(),
                path: "README.md".into(),
                text: "# Garden lights\n\nTurn **GPIO17** on at dusk.\n".into(),
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("code-preview").visible());
            assert!(window.try_find("code-editor").is_none());
            window.click("code-drawing-source", cx);
            window.render_frame(cx);
            assert!(window.find("code-editor").visible());
            window.click("code-drawing-source", cx);
            window.render_frame(cx);
            assert!(window.find("code-preview").visible());
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn the_helpers_changes_are_listed_in_files_and_shown_in_the_tab(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
                sessions: Vec::new(),
                sandboxed: false,
            },
            cx,
        );
        let s = session("c");
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        let _ = take_files(&commands);
        deliver(
            &events,
            CodeEvent::Folder {
                session_id: "c".into(),
                path: String::new(),
                entries: vec![sovra_core::code::FolderEntry {
                    path: "src".into(),
                    is_folder: true,
                }],
                truncated: false,
            },
            cx,
        );
        deliver(
            &events,
            CodeEvent::TurnStarted {
                session_id: "c".into(),
                prompt: "Say hi".into(),
            },
            cx,
        );
        deliver(
            &events,
            CodeEvent::Call {
                session_id: "c".into(),
                call: CodeCall {
                    request: None,
                    more_changes: Vec::new(),
                    call_id: "e-1".into(),
                    kind: CallKind::Change,
                    summary: "Edit src/lib.rs".into(),
                    state: CallState::Done,
                    note: None,
                    output: String::new(),
                    change: Some(FileChange::between("src/lib.rs", Some("hello\n"), "hi\n")),
                },
            },
            cx,
        );
        // A wide pane follows the finished edit on its own: the folder on the way to it
        // is listed, and the file opens as its diff.
        let wide = width >= 1600.;
        let mut sent = take_files(&commands);
        // The folder holding the file and the project folder list again at once, so
        // the new file shows in the tree before the turn ends.
        assert!(sent.contains(&CodeCommand::ListFolder {
            session_id: "c".into(),
            path: "src".into(),
        }));
        assert!(sent.contains(&CodeCommand::ListFolder {
            session_id: "c".into(),
            path: String::new(),
        }));
        if wide {
            assert!(sent.contains(&CodeCommand::OpenFile {
                session_id: "c".into(),
                path: "src/lib.rs".into(),
            }));
            // The next edit replaces the followed tab instead of adding one.
            deliver(
                &events,
                CodeEvent::Call {
                    session_id: "c".into(),
                    call: CodeCall {
                        request: None,
                        more_changes: Vec::new(),
                        call_id: "e-2".into(),
                        kind: CallKind::Change,
                        summary: "Edit src/main.rs".into(),
                        state: CallState::Done,
                        note: None,
                        output: String::new(),
                        change: Some(FileChange::between("src/main.rs", None, "fn main() {}\n")),
                    },
                },
                cx,
            );
            let followed = take_files(&commands);
            assert!(followed.contains(&CodeCommand::CloseFile {
                session_id: "c".into(),
                path: "src/lib.rs".into(),
            }));
            assert!(followed.contains(&CodeCommand::OpenFile {
                session_id: "c".into(),
                path: "src/main.rs".into(),
            }));
        } else {
            // Narrow: the folders list again, but no file opens on its own.
            assert!(
                !sent
                    .iter()
                    .any(|command| matches!(command, CodeCommand::OpenFile { .. }))
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                if window.try_find("code-files").is_none() {
                    window.click("code-toggle-files", cx);
                    window.render_frame(cx);
                }
                // The tree comes first; the helper's changes sit behind one line.
                reveal(window, "code-files-scroll", "code-changes-toggle", cx);
                window.click("code-changes-toggle", cx);
                reveal(window, "code-files-scroll", "code-change-src/lib.rs", cx);
                window.click("code-change-src/lib.rs", cx);
            })
            .unwrap();
            sent = take_files(&commands);
            assert_eq!(
                sent,
                [CodeCommand::OpenFile {
                    session_id: "c".into(),
                    path: "src/lib.rs".into(),
                }]
            );
        }
        deliver(
            &events,
            CodeEvent::FileOpened {
                session_id: "c".into(),
                path: "src/lib.rs".into(),
                text: "hi\n".into(),
            },
            cx,
        );
        // When the turn ends, every folder on screen is listed again.
        deliver(
            &events,
            CodeEvent::TurnEnded {
                session_id: "c".into(),
                error: None,
                undoable: true,
            },
            cx,
        );
        assert_eq!(
            take_files(&commands),
            [CodeCommand::ListFolder {
                session_id: "c".into(),
                path: String::new(),
            }]
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            // Opened from the change list, the tab shows the change first.
            assert!(window.find("code-changes").visible());
            assert!(window.try_find("code-editor").is_none());
            window.click("code-show-changes", cx);
            window.render_frame(cx);
            assert!(window.find("code-editor").visible());
            assert!(window.try_find("code-changes").is_none());
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn every_file_a_patch_changes_is_listed_in_files(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
                sessions: Vec::new(),
                sandboxed: false,
            },
            cx,
        );
        deliver(&events, CodeEvent::Opened(session("p")), cx);
        deliver(
            &events,
            CodeEvent::TurnStarted {
                session_id: "p".into(),
                prompt: "Rename the helpers".into(),
            },
            cx,
        );
        deliver(
            &events,
            CodeEvent::Call {
                session_id: "p".into(),
                call: CodeCall {
                    request: None,
                    call_id: "patch-1".into(),
                    kind: CallKind::Change,
                    summary: "Patch 2 files".into(),
                    state: CallState::Done,
                    note: None,
                    output: String::new(),
                    change: Some(FileChange::between("src/a.rs", Some("a\n"), "b\n")),
                    more_changes: vec![FileChange::between("src/new.rs", None, "fn new() {}\n")],
                },
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            if window.try_find("code-files").is_none() {
                window.click("code-toggle-files", cx);
                window.render_frame(cx);
            }
            reveal(window, "code-files-scroll", "code-changes-toggle", cx);
            window.click("code-changes-toggle", cx);
            reveal(window, "code-files-scroll", "code-change-src/a.rs", cx);
            reveal(window, "code-files-scroll", "code-change-src/new.rs", cx);
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn up_and_down_step_through_what_was_sent(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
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
            sessions: Vec::new(),
            sandboxed: false,
        },
        cx,
    );
    deliver(&events, CodeEvent::Opened(session("h")), cx);
    for prompt in ["Make it blue", "Make it blue", "Now add tests"] {
        deliver(
            &events,
            CodeEvent::TurnStarted {
                session_id: "h".into(),
                prompt: prompt.into(),
            },
            cx,
        );
        deliver(
            &events,
            CodeEvent::TurnEnded {
                session_id: "h".into(),
                error: None,
                undoable: false,
            },
            cx,
        );
    }
    let press = |key: &'static str, cx: &mut TestAppContext| -> String {
        cx.update_window(window.into(), |_, window, cx| {
            window.press(key, cx);
            window.render_frame(cx);
            window
                .find_by_label("Describe your next code change")
                .value()
                .unwrap_or_default()
                .to_owned()
        })
        .unwrap()
    };
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, "code-composer", "code-draft", cx);
        window.click("code-draft", cx);
    })
    .unwrap();
    // Newest first; a prompt sent twice in a row shows once; the oldest stays put.
    assert_eq!(press("up", cx), "Now add tests");
    assert_eq!(press("up", cx), "Make it blue");
    assert_eq!(press("up", cx), "Make it blue");
    assert_eq!(press("down", cx), "Now add tests");
    assert_eq!(press("down", cx), "");
    // Something typed is left alone: the arrows move the caret.
    cx.update_window(window.into(), |_, window, cx| window.input("draft", cx))
        .unwrap();
    assert_eq!(press("up", cx), "draft");
}

#[gpui_kit::test]
fn typing_an_at_offers_files_to_mention_at_every_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
                sessions: Vec::new(),
                sandboxed: false,
            },
            cx,
        );
        deliver(&events, CodeEvent::Opened(session("m")), cx);
        let _ = take_files(&commands);
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-composer", "code-draft", cx);
            window.click("code-draft", cx);
            window.input("Explain @li", cx);
        })
        .unwrap();
        settle(cx);
        let asked =
            std::iter::from_fn(|| commands.try_recv().ok()).find_map(|command| match command {
                Command::Code(CodeCommand::FindFiles { query, .. }) => Some(query),
                _ => None,
            });
        assert_eq!(asked.as_deref(), Some("li"));
        deliver(
            &events,
            CodeEvent::FilesFound {
                session_id: "m".into(),
                query: "li".into(),
                paths: vec!["src/lib.rs".into(), "src/list.rs".into()],
                truncated: false,
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-composer", "code-mention-src/lib.rs", cx);
            window.click("code-mention-src/lib.rs", cx);
            window.render_frame(cx);
            assert_eq!(
                window
                    .find_by_label("Describe your next code change")
                    .value(),
                Some("Explain @src/lib.rs ")
            );
            // A space ends the word, and the menu goes.
            assert!(window.try_find("code-mention-menu").is_none());
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn a_bang_runs_the_command_yourself(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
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
            sessions: Vec::new(),
            sandboxed: false,
        },
        cx,
    );
    deliver(&events, CodeEvent::Opened(session("b")), cx);
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, "code-composer", "code-draft", cx);
        window.click("code-draft", cx);
        window.input("!cargo test", cx);
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx);
    let sent = std::iter::from_fn(|| commands.try_recv().ok()).find_map(|command| match command {
        Command::Code(command @ (CodeCommand::Shell { .. } | CodeCommand::Send { .. })) => {
            Some(command)
        }
        _ => None,
    });
    assert_eq!(
        sent,
        Some(CodeCommand::Shell {
            session_id: "b".into(),
            command: "cargo test".into()
        })
    );
}

#[gpui_kit::test]
fn the_status_bar_shows_what_the_project_used(cx: &mut TestAppContext) {
    use sovra_core::code::usage::{TurnUsage, Usage};
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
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
            sessions: Vec::new(),
            sandboxed: false,
        },
        cx,
    );
    deliver(&events, CodeEvent::Opened(session("u")), cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("status-usage").is_none(),
            "nothing used yet"
        );
    })
    .unwrap();
    deliver(
        &events,
        CodeEvent::Usage {
            session_id: "u".into(),
            turn: TurnUsage {
                usage: Usage {
                    input: 12_000,
                    output: 300,
                    ..Usage::default()
                },
                cost: Some(40_000_000),
                context_used: 36_000,
                context_window: Some(200_000),
            },
        },
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let usage = window.find("status-usage");
        assert!(usage.visible());
        assert_eq!(
            usage.label(),
            Some("Used so far: 12.3k tokens · $0.04 · 18% of context")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_request_can_be_gone_back_to_from_the_conversation(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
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
            sessions: Vec::new(),
            sandboxed: false,
        },
        cx,
    );
    deliver(&events, CodeEvent::Opened(session("r")), cx);
    deliver(
        &events,
        CodeEvent::TurnStarted {
            session_id: "r".into(),
            prompt: "Make it blue".into(),
        },
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(("code-go-back", 0usize)).is_none(),
            "not while it works"
        );
    })
    .unwrap();
    deliver(
        &events,
        CodeEvent::TurnEnded {
            session_id: "r".into(),
            error: None,
            undoable: true,
        },
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        reveal(
            window,
            "code-workspace-scroll",
            ("code-go-back", 0usize),
            cx,
        );
        window.click(("code-go-back", 0usize), cx);
    })
    .unwrap();
    let sent = std::iter::from_fn(|| commands.try_recv().ok()).find_map(|command| match command {
        Command::Code(command @ CodeCommand::RevertToEntry { .. }) => Some(command),
        _ => None,
    });
    assert_eq!(
        sent,
        Some(CodeCommand::RevertToEntry {
            session_id: "r".into(),
            entry: 0
        })
    );
}

#[gpui_kit::test]
fn the_start_page_is_one_button_at_every_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
                sessions: Vec::new(),
                sandboxed: false,
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            // One button and a typed path under it; everything else waits under More.
            reveal(window, "code-workspace-scroll", "code-start-project", cx);
            reveal(window, "code-workspace-scroll", "code-folder-path", cx);
            window.click("code-folder-path", cx);
            window.input("~/Projects/garden", cx);
            window.press("enter", cx);
            for id in [
                "code-start-model",
                "code-start-language",
                "code-start-connect",
                "code-recent",
            ] {
                assert!(
                    window.try_find(id).is_none(),
                    "{id} has no place on the start page"
                );
            }
        })
        .unwrap();
        settle(cx);
        // The typed path opens straight away; the runtime expands the leading ~.
        assert!(matches!(
            take(&commands),
            CodeCommand::OpenTyped { folder } if folder == "~/Projects/garden"
        ));
        deliver(&events, CodeEvent::Opened(session("m")), cx);
        assert!(
            take_files(&commands).len() == 1 && commands.try_recv().is_err(),
            "only the folder listing follows"
        );
    }
}

#[gpui_kit::test]
fn empty_state_open_folder_asks_before_creating_a_missing_folder(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        design::set_interface_scale(InterfaceScale::from_percent(100), cx);
    });
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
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
            sessions: Vec::new(),
            sandboxed: false,
        },
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        reveal(window, "code-workspace-scroll", "code-folder-path", cx);
        window.click("code-folder-path", cx);
        window.input("~/Projects/new-pulseboard", cx);
        reveal(window, "code-workspace-scroll", "code-start-here", cx);
        window.click("code-start-here", cx);
    })
    .unwrap();
    settle(cx);
    assert!(matches!(
        take(&commands),
        CodeCommand::OpenTyped { folder } if folder == "~/Projects/new-pulseboard"
    ));
    deliver(
        &events,
        CodeEvent::FolderMissing {
            folder: "/home/me/Projects/new-pulseboard".into(),
        },
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        reveal(window, "code-workspace-scroll", "code-folder-missing", cx);
        reveal(window, "code-workspace-scroll", "code-folder-create", cx);
        assert_eq!(
            window.find("code-folder-missing-path").label(),
            Some("/home/me/Projects/new-pulseboard")
        );
        assert_eq!(
            window.find("code-folder-create").label(),
            Some("Create the folder")
        );
        window.click("code-folder-create", cx);
    })
    .unwrap();
    settle(cx);
    assert!(matches!(
        take(&commands),
        CodeCommand::Open { folder } if folder == "/home/me/Projects/new-pulseboard"
    ));
}

#[gpui_kit::test]
fn modes_switch_from_the_composer_and_projects_leave_the_list(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
        let s = session("m");
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![s.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        let _ = take_files(&commands);
        // The mode is one word beside the message box; its list opens on a click.
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-modes").is_none());
            reveal(window, "code-composer", "code-mode-chip", cx);
            window.click("code-mode-chip", cx);
            window.render_frame(cx);
            reveal(window, "code-composer", "code-mode-auto", cx);
            assert!(
                window.try_find("code-mode-bypass").is_none(),
                "no sandbox, no Bypass"
            );
            window.click("code-mode-auto", cx);
        })
        .unwrap();
        settle(cx);
        assert_eq!(
            take(&commands),
            CodeCommand::SetMode {
                session_id: "m".into(),
                mode: PermissionMode::Auto,
            }
        );
        deliver(
            &events,
            CodeEvent::ModeChanged {
                session_id: "m".into(),
                mode: PermissionMode::Auto,
            },
            cx,
        );
        // Shift+Tab cycles to the next available mode.
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-composer", "code-draft", cx);
            window.click("code-draft", cx);
            window.press("shift-tab", cx);
        })
        .unwrap();
        settle(cx);
        assert_eq!(
            take(&commands),
            CodeCommand::SetMode {
                session_id: "m".into(),
                mode: PermissionMode::Auto.next(false),
            }
        );
        deliver(
            &events,
            CodeEvent::ModeChanged {
                session_id: "m".into(),
                mode: PermissionMode::Auto.next(false),
            },
            cx,
        );
        // A session is put away from the Sessions page.
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("code-agents-open", cx);
            reveal(window, "code-agents", "code-session-remove-m", cx);
            window.click("code-session-remove-m", cx);
            window.render_frame(cx);
            reveal(window, "code-agents", "code-remove-confirm", cx);
            window.click("code-remove-confirm", cx);
        })
        .unwrap();
        settle(cx);
        assert_eq!(
            take(&commands),
            CodeCommand::Archive {
                session_id: "m".into()
            }
        );
    }
}

#[gpui_kit::test]
fn a_slash_in_the_box_offers_commands_and_skills(cx: &mut TestAppContext) {
    use sovra_core::code::SlashCommand;
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
        let s = session("s");
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![s.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        let _ = take_files(&commands);
        deliver(
            &events,
            CodeEvent::SlashCommandsLoaded {
                session_id: "s".into(),
                commands: vec![SlashCommand {
                    name: "review".into(),
                    description: "Review the last change".into(),
                    agent: None,
                    model: None,
                    subagent: false,
                    template: "Review $ARGUMENTS".into(),
                    source: sovra_core::code::SlashCommandSource::Project,
                }],
            },
            cx,
        );
        // A command file: /rev → /review, and Enter runs it with its arguments.
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-composer", "code-draft", cx);
            window.click("code-draft", cx);
            window.input("/rev", cx);
            window.render_frame(cx);
            reveal(window, "code-composer", "code-slash-review", cx);
            window.click("code-slash-review", cx);
            window.render_frame(cx);
            reveal(window, "code-composer", "code-draft", cx);
            window.click("code-draft", cx);
            window.input("now", cx);
            window.press("enter", cx);
        })
        .unwrap();
        settle(cx);
        let mut sent = std::iter::from_fn(|| commands.try_recv().ok()).filter_map(|c| match c {
            Command::Code(CodeCommand::RunSlash {
                name, arguments, ..
            }) => Some((name, arguments)),
            _ => None,
        });
        assert_eq!(sent.next(), Some(("review".to_owned(), "now".to_owned())));
        // A Skills-page skill: the helper is told about it as a mention.
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-composer", "code-draft", cx);
            window.click("code-draft", cx);
            window.input("/cod", cx);
            window.render_frame(cx);
            reveal(window, "code-composer", "code-slash-coding", cx);
            window.click("code-slash-coding", cx);
            window.render_frame(cx);
            reveal(window, "code-composer", "code-draft", cx);
            window.click("code-draft", cx);
            window.input("a todo app", cx);
            window.press("enter", cx);
        })
        .unwrap();
        settle(cx);
        let sent: Vec<Command> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        let prompt = sent.iter().find_map(|c| match c {
            Command::Code(CodeCommand::Send { prompt, .. }) => Some(prompt.clone()),
            _ => None,
        });
        assert_eq!(prompt.as_deref(), Some("@coding a todo app"), "{sent:?}");
        // Built-in commands: the menu lists them, and each does its job. Draft saves
        // come and go in between.
        let action = |commands: &async_channel::Receiver<Command>| {
            std::iter::from_fn(|| commands.try_recv().ok())
                .find_map(|command| match command {
                    Command::Code(CodeCommand::SaveDraft { .. }) => None,
                    Command::Code(command) => Some(command),
                    _ => None,
                })
                .expect("a command was sent")
        };
        let typed = |text: &'static str, cx: &mut TestAppContext| {
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "code-composer", "code-draft", cx);
                window.click("code-draft", cx);
                window.input(text, cx);
                window.press("enter", cx);
            })
            .unwrap();
            settle(cx);
        };
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-composer", "code-draft", cx);
            window.click("code-draft", cx);
            window.input("/ex", cx);
            window.render_frame(cx);
            reveal(window, "code-composer", "code-slash-export", cx);
        })
        .unwrap();
        typed("port", cx);
        assert_eq!(
            action(&commands),
            CodeCommand::ExportConversation {
                session_id: "s".into()
            }
        );
        typed("/compact", cx);
        assert_eq!(
            action(&commands),
            CodeCommand::Compact {
                session_id: "s".into()
            }
        );
        typed("/init keep it short", cx);
        let CodeCommand::Send { prompt, .. } = action(&commands) else {
            panic!("/init sends a request");
        };
        assert!(prompt.contains("AGENTS.md") && prompt.contains("keep it short"));
        typed("/help", cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("code-info").visible());
            window.click("code-info-close", cx);
            window.render_frame(cx);
            assert!(window.try_find("code-info").is_none());
        })
        .unwrap();
        assert!(
            std::iter::from_fn(|| commands.try_recv().ok())
                .all(|command| matches!(command, Command::Code(CodeCommand::SaveDraft { .. }))),
            "/help sends nothing"
        );
        typed("/sessions", cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("code-agents").visible());
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn typing_while_the_helper_works_steers_or_waits_at_every_size(cx: &mut TestAppContext) {
    use sovra_core::code::inbox::{Delivery, QueuedMessage};
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
        let s = session("w");
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![s.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        deliver(
            &events,
            CodeEvent::TurnStarted {
                session_id: "w".into(),
                prompt: "Tidy the project".into(),
            },
            cx,
        );
        let action = |commands: &async_channel::Receiver<Command>| {
            std::iter::from_fn(|| commands.try_recv().ok())
                .find_map(|command| match command {
                    Command::Code(
                        CodeCommand::SaveDraft { .. } | CodeCommand::ListFolder { .. },
                    ) => None,
                    Command::Code(command) => Some(command),
                    _ => None,
                })
                .expect("a command was sent")
        };
        // Enter while it works gives the message to the helper at its next step;
        // Send shows beside Stop once there is something to send.
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-composer", "code-draft", cx);
            assert!(window.try_find("code-send").is_none());
            window.click("code-draft", cx);
            window.input("Use tabs", cx);
            window.render_frame(cx);
            reveal(window, "code-composer", "code-send", cx);
            reveal(window, "code-composer", "code-stop", cx);
            reveal(window, "code-composer", "code-draft", cx);
            window.click("code-draft", cx);
            window.press("enter", cx);
        })
        .unwrap();
        settle(cx);
        assert_eq!(
            action(&commands),
            CodeCommand::Send {
                session_id: "w".into(),
                prompt: "Use tabs".into()
            }
        );
        // The platform queue shortcut waits until the helper finishes.
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-composer", "code-draft", cx);
            window.click("code-draft", cx);
            window.input("Then write the docs", cx);
            window.press("secondary-enter", cx);
        })
        .unwrap();
        settle(cx);
        assert_eq!(
            action(&commands),
            CodeCommand::Queue {
                session_id: "w".into(),
                prompt: "Then write the docs".into()
            }
        );
        // Waiting messages show above the box, each with what happens to it.
        deliver(
            &events,
            CodeEvent::Inbox {
                session_id: "w".into(),
                messages: vec![
                    QueuedMessage {
                        id: 1,
                        text: "Use tabs".into(),
                        delivery: Delivery::Steer,
                    },
                    QueuedMessage {
                        id: 2,
                        text: "Then write the docs".into(),
                        delivery: Delivery::Queue,
                    },
                ],
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            assert!(window.try_find(("code-inbox-send", 1u64)).is_none());
            reveal(window, "code-composer", ("code-inbox-send", 2u64), cx);
            window.click(("code-inbox-send", 2u64), cx);
        })
        .unwrap();
        assert_eq!(
            action(&commands),
            CodeCommand::SendQueued {
                session_id: "w".into(),
                id: 2
            }
        );
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "code-composer", ("code-inbox-remove", 1u64), cx);
            window.click(("code-inbox-remove", 1u64), cx);
        })
        .unwrap();
        assert_eq!(
            action(&commands),
            CodeCommand::Unqueue {
                session_id: "w".into(),
                id: 1
            }
        );
        // Read mid-turn, it joins the conversation and leaves the list.
        deliver(
            &events,
            CodeEvent::Steered {
                session_id: "w".into(),
                prompt: "Use tabs".into(),
            },
            cx,
        );
        deliver(
            &events,
            CodeEvent::Inbox {
                session_id: "w".into(),
                messages: Vec::new(),
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-inbox").is_none());
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn the_conversation_has_the_page_until_files_are_asked_for(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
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
            sessions: Vec::new(),
            sandboxed: false,
        },
        cx,
    );
    deliver(&events, CodeEvent::Opened(session("l")), cx);
    let _ = take_files(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        // A 1280-wide window: the conversation, and no empty editor beside it. Files
        // come when they are asked for, and so does the list of projects while there
        // is only one.
        assert!(window.try_find("code-session-list").is_none());
        assert!(window.try_find("code-files").is_none());
        assert!(window.try_find("code-editor-empty").is_none());
        assert!(window.find("code-workspace-scroll").visible());
        window.click("code-toggle-files", cx);
        window.render_frame(cx);
        assert!(window.find("code-files").visible());
        assert!(window.find("code-workspace-scroll").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_status_says_what_the_helper_is_doing_while_it_works(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
        let s = session("w");
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![s.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        let _ = take_files(&commands);
        deliver(
            &events,
            CodeEvent::TurnStarted {
                session_id: "w".into(),
                prompt: "Fix the build".into(),
            },
            cx,
        );
        // Before anything streams, the status says it is planning.
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-workspace-scroll", "code-working", cx);
            assert_eq!(
                window.find("code-working").label(),
                Some("Reading your request and planning…")
            );
            assert!(window.find("code-working-elapsed").visible());
            assert!(window.try_find("code-working-detail").is_none());
        })
        .unwrap();
        // A thought shows its latest line, even with thinking folded away.
        deliver(
            &events,
            CodeEvent::Delta {
                session_id: "w".into(),
                thinking: true,
                text: "The error is in main.rs.\nI'll read it first.".into(),
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-workspace-scroll", "code-working", cx);
            assert_eq!(window.find("code-working").label(), Some("Thinking…"));
            assert!(window.find("code-working-detail").visible());
        })
        .unwrap();
        // Tool-call arguments on the wire show nothing until the step ends: the card
        // says the step is being prepared rather than looking stalled.
        deliver(
            &events,
            CodeEvent::Preparing {
                session_id: "w".into(),
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-workspace-scroll", "code-working", cx);
            assert_eq!(
                window.find("code-working").label(),
                Some("Preparing the next step…")
            );
            assert!(window.find("code-working-detail").visible());
        })
        .unwrap();
        // A running command is named, with its latest output line, and its last
        // lines show under its own row.
        deliver(
            &events,
            CodeEvent::Call {
                session_id: "w".into(),
                call: CodeCall {
                    request: None,
                    more_changes: Vec::new(),
                    call_id: "c-1".into(),
                    kind: CallKind::Command,
                    summary: "Run the tests: cargo test".into(),
                    state: CallState::Running,
                    note: None,
                    output: "Compiling app\nrunning 4 tests\n".into(),
                    change: None,
                },
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-workspace-scroll", "code-working", cx);
            assert_eq!(
                window.find("code-working").label(),
                Some("Now: Run the tests: cargo test")
            );
            assert!(window.find("code-working-progress").visible());
            reveal(window, "code-workspace-scroll", "code-call-live-c-1", cx);
            assert!(window.find("code-call-live-c-1").visible());
        })
        .unwrap();
        // When it finishes, the row says how it ended instead of staying mute.
        deliver(
            &events,
            CodeEvent::Call {
                session_id: "w".into(),
                call: CodeCall {
                    request: None,
                    more_changes: Vec::new(),
                    call_id: "c-1".into(),
                    kind: CallKind::Command,
                    summary: "Run the tests: cargo test".into(),
                    state: CallState::Done,
                    note: None,
                    output: "Compiling app\nrunning 4 tests\ntest result: ok\n".into(),
                    change: None,
                },
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-call-live-c-1").is_none());
            reveal(window, "code-workspace-scroll", "code-call-hint-c-1", cx);
            // What the command came back with is said, so a phone can show it too.
            assert!(window.find("code-call-hint-c-1").label().is_some());
        })
        .unwrap();
        // The turn ending removes the status.
        deliver(
            &events,
            CodeEvent::TurnEnded {
                session_id: "w".into(),
                error: None,
                undoable: false,
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-working").is_none());
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn code_goal_controls_and_durable_draft_work_at_every_size(cx: &mut TestAppContext) {
    use sovra_core::code::goal::{GoalState, GoalStatus};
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
            let take_goal = || {
                let seen: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
                seen.iter()
                    .find_map(|command| match command {
                        Command::Code(command @ CodeCommand::Goal { .. }) => Some(command.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| {
                        panic!("No goal command at {width}x{height}, {scale}% {mode:?}: {seen:?}")
                    })
            };
            deliver(
                &events,
                CodeEvent::Loaded {
                    sessions: vec![],
                    sandboxed: false,
                },
                cx,
            );
            let mut saved = session("goal-session");
            saved.draft = "/goal Read the parser and check its tests".into();
            deliver(&events, CodeEvent::Opened(saved.clone()), cx);
            deliver(
                &events,
                CodeEvent::TurnStarted {
                    session_id: saved.id.clone(),
                    prompt: "Earlier work".into(),
                },
                cx,
            );
            let send_goal = |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                window.render_frame(cx);
                // At 200% in a short window the multiline input can be taller
                // than its scroll pane; bring its click target into view.
                for _ in 0..4 {
                    let pane = window.find("code-composer").bounds();
                    let input = window.find("code-draft").bounds();
                    if (input.center().y - pane.center().y).abs() < px(1.) {
                        break;
                    }
                    window.scroll(
                        "code-composer",
                        ScrollDelta::Pixels(point(px(0.), pane.center().y - input.center().y)),
                        cx,
                    );
                    window.render_frame(cx);
                }
                let pane = window.find("code-composer").bounds();
                let input = window.find("code-draft").bounds();
                assert!(
                    input.center().y > pane.top() && input.center().y < pane.bottom(),
                    "input centre must sit inside the visible composer"
                );
                window.click("code-draft", cx);
                window.render_frame(cx);
                assert_eq!(
                    window.within("code-draft").find("input-state").focused(),
                    Some(true),
                    "composer focus at {width}x{height}, {scale}% {mode:?}: input={input:?}, pane={pane:?}"
                );
            };
            cx.update_window(window.into(), |_, window, cx| send_goal(window, cx))
                .unwrap();
            cx.update_window(window.into(), |_, window, cx| window.press("enter", cx))
                .unwrap();
            let goal_command = CodeCommand::Goal {
                session_id: saved.id.clone(),
                input: "Read the parser and check its tests".into(),
            };
            assert_eq!(
                take_goal(),
                goal_command.clone(),
                "goal submit or retry at {width}x{height}, {scale}% {mode:?}"
            );
            deliver(
                &events,
                CodeEvent::Error("Could not save the goal".into()),
                cx,
            );
            // Retry uses the intact objective, even while another turn runs.
            cx.update_window(window.into(), |_, window, cx| send_goal(window, cx))
                .unwrap();
            cx.update_window(window.into(), |_, window, cx| window.press("enter", cx))
                .unwrap();
            assert_eq!(
                take_goal(),
                goal_command.clone(),
                "goal submit or retry at {width}x{height}, {scale}% {mode:?}"
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.press(
                    if cfg!(target_os = "macos") {
                        "cmd-down"
                    } else {
                        "ctrl-end"
                    },
                    cx,
                );
                window.input(" and lint", cx);
            })
            .unwrap();
            deliver(
                &events,
                CodeEvent::GoalAccepted {
                    session_id: saved.id.clone(),
                    input: "Read the parser and check its tests".into(),
                },
                cx,
            );
            while commands.try_recv().is_ok() {}
            cx.update_window(window.into(), |_, window, cx| send_goal(window, cx))
                .unwrap();
            cx.update_window(window.into(), |_, window, cx| window.press("enter", cx))
                .unwrap();
            let submitted: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
            assert!(submitted.iter().any(|c| matches!(c, Command::Code(CodeCommand::Goal { input, .. }) if input.contains("and lint"))), "a late acknowledgement must preserve newer typing: {submitted:?}");
            let mut goal = GoalState::new(1, "Verify the parser ".repeat(80)).unwrap();
            for (status, control, command) in [
                (GoalStatus::Active, "code-goal-pause", "pause"),
                (GoalStatus::Paused, "code-goal-resume", "resume"),
                (GoalStatus::Complete, "code-goal-clear", "clear"),
            ] {
                goal.status = status;
                deliver(
                    &events,
                    CodeEvent::GoalChanged {
                        session_id: saved.id.clone(),
                        goal: Some(goal.clone()),
                    },
                    cx,
                );
                while commands.try_recv().is_ok() {}
                cx.update_window(window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    reveal(window, "code-composer", control, cx);
                    window.click(control, cx);
                })
                .unwrap();
                assert_eq!(
                    take_goal(),
                    CodeCommand::Goal {
                        session_id: saved.id.clone(),
                        input: command.into()
                    },
                    "{control} at {width}x{height}, {scale}% {mode:?}"
                );
            }
            deliver(
                &events,
                CodeEvent::GoalChanged {
                    session_id: saved.id.clone(),
                    goal: None,
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.try_find("code-goal-status").is_none());
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn the_status_bar_names_the_model_that_is_coding(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell_entity = None;
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Code, cx);
            shell
        });
        shell_entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = shell_entity.unwrap();
    assert_eq!(take(&commands), CodeCommand::Load);
    let mut s = session("m");
    s.model = Some(ModelKey {
        connection_id: "openrouter".into(),
        model_id: "google/gemini-4-argon".into(),
    });
    deliver(
        &events,
        CodeEvent::Loaded {
            sessions: vec![s.clone()],
            sandboxed: false,
        },
        cx,
    );
    assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
    deliver(&events, CodeEvent::Opened(s), cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("status-model").label(),
            Some("google/gemini-4-argon")
        );
    })
    .unwrap();
    // Away from the Code tab the bar names the chat model again.
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
        window.render_frame(cx);
        assert_ne!(
            window.find("status-model").label(),
            Some("google/gemini-4-argon")
        );
    })
    .unwrap();
}

/// A step the helper finished, for a long conversation.
fn read_step(n: usize) -> CodeEvent {
    CodeEvent::Call {
        session_id: "long".into(),
        call: CodeCall {
            request: None,
            more_changes: Vec::new(),
            call_id: format!("r-{n}"),
            kind: CallKind::Look,
            summary: format!("Read src/file{n}.ts"),
            state: CallState::Done,
            note: None,
            output: "1 | export {}\n".into(),
            change: None,
        },
    }
}

/// Whether the row that says the helper is working, the last line of the
/// conversation, is inside the conversation's window.
fn newest_line_shows(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) -> bool {
    // Allow the extra frame needed after the strip changes the pane height.
    for _ in 0..4 {
        window.render_frame(cx);
    }
    let pane = window.find("code-workspace-scroll").bounds();
    window
        .try_find("code-working")
        .is_some_and(|row| row.visible() && row.bounds().bottom() <= pane.bottom() + px(1.))
}

#[gpui_kit::test]
fn the_conversation_stays_on_its_newest_line_until_the_reader_scrolls_up(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 800., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
        let s = session("long");
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![s.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        let _ = take_files(&commands);
        deliver(
            &events,
            CodeEvent::TurnStarted {
                session_id: "long".into(),
                prompt: "Build it all".into(),
            },
            cx,
        );
        for n in 0..80 {
            deliver(&events, read_step(n), cx);
        }
        cx.update_window(window.into(), |_, window, cx| {
            assert!(
                newest_line_shows(window, cx),
                "{width}x{height} at {scale}%"
            );
            // Less room for the same text is not the reader leaving the end.
            window.click("code-more", cx);
            assert!(
                newest_line_shows(window, cx),
                "More open, {width}x{height}, pane {:?}, row {:?}",
                window.find("code-workspace-scroll").bounds(),
                window.try_find("code-working").map(|w| w.bounds())
            );
            window.click("code-more", cx);
            assert!(newest_line_shows(window, cx));
            // The reader scrolls up to read an earlier step.
            window.scroll(
                "code-workspace-scroll",
                ScrollDelta::Pixels(point(px(0.), px(400.))),
                cx,
            );
            assert!(
                !newest_line_shows(window, cx),
                "scrolled up, {width}x{height}"
            );
        })
        .unwrap();
        // More arrives: they are left where they are reading.
        for n in 80..90 {
            deliver(&events, read_step(n), cx);
        }
        cx.update_window(window.into(), |_, window, cx| {
            assert!(
                !newest_line_shows(window, cx),
                "pulled down, {width}x{height}"
            );
            // Back at the very end, it follows again.
            for _ in 0..40 {
                window.scroll(
                    "code-workspace-scroll",
                    ScrollDelta::Pixels(point(px(0.), px(-600.))),
                    cx,
                );
                window.render_frame(cx);
            }
            assert!(
                newest_line_shows(window, cx),
                "back at the end, {width}x{height}"
            );
        })
        .unwrap();
        for n in 90..100 {
            deliver(&events, read_step(n), cx);
        }
        cx.update_window(window.into(), |_, window, cx| {
            assert!(
                newest_line_shows(window, cx),
                "follows again, {width}x{height}"
            );
        })
        .unwrap();
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
}

#[gpui_kit::test]
fn the_terminal_shows_its_last_rows_where_the_prompt_is(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
        let s = session("long");
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![s.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        let _ = take_files(&commands);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("code-terminal-tab", cx);
            window.render_frame(cx);
        })
        .unwrap();
        settle(cx);
        // The shell has the rows the page asked for.
        let asked = std::iter::from_fn(|| commands.try_recv().ok())
            .filter_map(|command| match command {
                Command::Code(
                    CodeCommand::ConsoleOpen { rows, .. } | CodeCommand::ConsoleResize { rows, .. },
                ) => Some(rows),
                _ => None,
            })
            .last()
            .expect("the terminal has a size");
        // A full screen of output with the prompt on the last row.
        let mut rows: Vec<String> = (1..asked).map(|n| n.to_string()).collect();
        rows.push("> ".into());
        deliver(
            &events,
            CodeEvent::Console {
                console: sovra_core::code::console::FIRST,
                session_id: "long".into(),
                screen: Some(sovra_core::code::console::ConsoleScreen {
                    shell: String::new(),
                    styles: vec![Vec::new(); rows.len()],
                    history: 0,
                    scrolled: 0,
                    application_cursor: false,
                    bracketed_paste: false,
                    rows,
                    cursor: Some((asked - 1, 2)),
                    cols: 80,
                    title: String::new(),
                    ended: None,
                }),
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.scroll(
                "code-session-area",
                ScrollDelta::Pixels(point(px(0.), px(-10_000.))),
                cx,
            );
            window.render_frame(cx);
            let strip = window.find("code-session-area").bounds();
            let terminal = window.find("code-console").bounds();
            assert!(
                terminal.bottom() <= strip.bottom() + px(1.),
                "the prompt row is cut off at {width}x{height}, {scale}%: {terminal:?} in {strip:?}"
            );
        })
        .unwrap();
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
}

#[gpui_kit::test]
fn more_opens_in_view_however_long_the_conversation_is(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 800., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
        let s = session("long");
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![s.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        let _ = take_files(&commands);
        // A long turn: many finished steps keep the conversation scrolled to its end.
        deliver(
            &events,
            CodeEvent::TurnStarted {
                session_id: "long".into(),
                prompt: "Build it all".into(),
            },
            cx,
        );
        for n in 0..40 {
            deliver(
                &events,
                CodeEvent::Call {
                    session_id: "long".into(),
                    call: CodeCall {
                        request: None,
                        more_changes: Vec::new(),
                        call_id: format!("r-{n}"),
                        kind: CallKind::Look,
                        summary: format!("Read src/file{n}.ts"),
                        state: CallState::Done,
                        note: None,
                        output: "1 | export {}\n".into(),
                        change: None,
                    },
                },
                cx,
            );
        }
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("code-more", cx);
            window.render_frame(cx);
            // The panel is on screen at once without scrolling: above the conversation,
            // or beside it where there is room.
            let strip = window.find("code-strip-scroll");
            assert!(strip.visible());
            let scroll = window.find("code-workspace-scroll").bounds();
            assert!(
                strip.bounds().bottom() <= scroll.top() + px(1.)
                    || strip.bounds().left() >= scroll.right() - px(1.)
            );
            assert!(window.find("code-more-panel").visible());
            // A short window scrolls inside the panel, never the conversation.
            reveal(window, "code-strip-scroll", "code-model", cx);
            let strip = window.find("code-strip-scroll").bounds();
            let model = window.find("code-model").bounds();
            assert!(model.top() >= strip.top() - px(1.));
            assert!(model.bottom() <= strip.bottom() + px(1.));
            // The conversation and the box still have their room.
            assert!(window.find("code-draft").visible());
            window.click("code-more", cx);
            window.render_frame(cx);
            assert!(window.try_find("code-strip-scroll").is_none());
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn the_thinking_level_is_a_chip_above_the_box_and_a_choice_under_more(cx: &mut TestAppContext) {
    use sovra_core::ai_tiers::ThinkingLevel;
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 800., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
        let s = session("think");
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![s.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        let _ = take_files(&commands);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            // The chip says what works and how hard it thinks, in plain words.
            reveal(window, "code-composer", "code-setup-chip", cx);
            assert_eq!(
                window.find("code-setup-chip").label(),
                Some("Same as chat · Think a little")
            );
            // One click opens More, where the level is a choice.
            window.click("code-setup-chip", cx);
            window.render_frame(cx);
            assert!(window.find("code-more-panel").visible());
            reveal(window, "code-strip-scroll", "code-thinking-level", cx);
            assert!(window.find("code-thinking-level").visible());
        })
        .unwrap();
        // The runtime's answer updates the chip.
        deliver(
            &events,
            CodeEvent::ThinkingChanged {
                session_id: "think".into(),
                level: ThinkingLevel::High,
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-composer", "code-setup-chip", cx);
            assert_eq!(
                window.find("code-setup-chip").label(),
                Some("Same as chat · Think hard")
            );
        })
        .unwrap();
    }
}

/// What a running app has: the built-in skills, the coding helper switched on.
fn load_skills(events: &async_channel::Sender<Event>, cx: &mut TestAppContext) {
    events
        .send_blocking(Event::Skills(sovra_core::skills::SkillEvent::Loaded {
            skills: sovra_core::skills::builtin_skills(),
            issues: Vec::new(),
        }))
        .expect("the shell still receives events");
    settle(cx);
}

fn type_in_chat(
    shell: &gpui_kit::Entity<Shell>,
    window: gpui_kit::AnyWindowHandle,
    text: &str,
    cx: &mut TestAppContext,
) {
    cx.update_window(window, |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft(text, window, cx);
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
    })
    .expect("the window is still open");
    settle(cx);
}

/// What words alone miss, the chat helper understands: its Open in Code offer takes
/// the person there, as if the words had been caught before sending. From the
/// screenshot that stayed in chat: a typo hid the wish.
#[gpui_kit::test]
fn the_chat_helpers_code_offer_takes_the_person_to_code(cx: &mut TestAppContext) {
    const TYPED: &str = "I wnat to start a new coding project that's for making a \
                         presnetaiton deck, it should be html and css";
    let offer = |session_id: String| Event::AgUiSurface {
        session_id,
        widget: sovra_core::AgUiWidget::CodeOffer(sovra_core::code::entry::CodeOffer {
            request: "A presentation deck in HTML and CSS".into(),
            board: None,
        }),
    };
    for stays_in_chat in [true, false] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| sovra_ui::init(client, cx));
        let mut shell_entity = None;
        let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            shell_entity = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let shell = shell_entity.expect("the window built its shell");
        load_skills(&events, cx);
        let session_id = cx.update(|cx| shell.read(cx).workspace().session_id.clone());
        type_in_chat(&shell, window.into(), TYPED, cx);
        // The words went to the chat helper, which reads them.
        cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat));
        if !stays_in_chat {
            cx.update(|cx| shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx)));
        }
        events
            .send_blocking(offer(session_id))
            .expect("the shell still receives events");
        settle(cx);
        let tab = cx.update(|cx| shell.read(cx).workspace().active_tab);
        if stays_in_chat {
            assert_eq!(tab, NavTab::Code);
            assert_eq!(
                take(&commands),
                CodeCommand::SuggestFolder {
                    name: sovra_core::project_folder_name("A presentation deck in HTML and CSS"),
                }
            );
        } else {
            // Somewhere else by then: not pulled away; the card waits in the chat.
            assert_eq!(tab, NavTab::Skills);
        }
    }
}

#[gpui_kit::test]
fn a_build_request_in_chat_moves_to_code_and_starts_in_the_chosen_folder(cx: &mut TestAppContext) {
    const REQUEST: &str = "Build a website for our garden club";
    const SUGGESTED: &str = "/home/me/Sovra Projects/website-garden-club";
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        });
        let mut shell_entity = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            shell_entity = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let shell = shell_entity.unwrap();
        load_skills(&events, cx);
        type_in_chat(&shell, window.into(), REQUEST, cx);
        // No chat reply: Code takes the request, and the last project reopening on
        // its own does not cover the Start page or receive the request.
        cx.update(|cx| {
            assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Code);
            assert_eq!(shell.read(cx).workspace().messages.len(), 0);
        });
        // Before any project opens, Code asks where this new one could be saved.
        assert_eq!(
            take(&commands),
            CodeCommand::SuggestFolder {
                name: "website-garden-club".into(),
            }
        );
        assert_eq!(take(&commands), CodeCommand::Load);
        let last = session("m");
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![last.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(last), cx);
        deliver(
            &events,
            CodeEvent::FolderSuggested {
                name: "website-garden-club".into(),
                folder: SUGGESTED.into(),
            },
            cx,
        );
        let _ = take_files(&commands);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            // The first thing asked is where to save: the suggested folder, another
            // one, or (said out loud) the project that was already open.
            // The big title wraps taller than a minimum window at 200% text; it only
            // has to stay inside the pane's width, and the page scrolls.
            let pane = window.find("code-workspace-scroll").bounds();
            let title = window.find("code-start-title").bounds();
            assert!(
                title.left() >= pane.left() - px(1.) && title.right() <= pane.right() + px(1.),
                "the title exceeds its pane: {title:?} vs {pane:?}"
            );
            for id in [
                "code-carried",
                "code-folder-label",
                "code-folder-path",
                "code-start-here",
                "code-start-project",
                "code-keep-working",
            ] {
                reveal(window, "code-workspace-scroll", id, cx);
            }
            assert_eq!(
                window.find("code-start-project").label(),
                Some("Choose another folder…")
            );
            assert!(window.try_find("code-composer").is_none());
            reveal(window, "code-workspace-scroll", "code-start-here", cx);
            window.click("code-start-here", cx);
        })
        .unwrap();
        settle(cx);
        assert!(matches!(
            take(&commands),
            CodeCommand::Open { folder } if folder == SUGGESTED
        ));
        // The chosen folder opens and the helper starts on the request at once.
        deliver(&events, CodeEvent::Opened(session("n")), cx);
        cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        settle(cx);
        assert_eq!(
            take(&commands),
            CodeCommand::Send {
                session_id: "n".into(),
                prompt: REQUEST.into(),
            }
        );
    }
}

/// The conversation that once stayed in chat: the chat had just found the Pi, and
/// "a new project on it" now goes to Code, asks where to save it, and opens it
/// set up for that Pi, waiting to be told what to make.
#[gpui_kit::test]
fn a_new_project_on_the_pi_the_chat_was_about_opens_code_for_that_pi(cx: &mut TestAppContext) {
    const SUGGESTED: &str = "/home/me/Sovra Projects/raspberry-pi-project";
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        });
        let mut shell_entity = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            shell_entity = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let shell = shell_entity.unwrap();
        load_skills(&events, cx);
        let mut thread = sovra_core::ChatThread::new("pi-chat", sovra_core::Timestamp(1));
        thread.messages.push(sovra_core::ChatMessage::user(
            "u1",
            "Can you see my Raspberry Pi 4?",
            "Earlier",
        ));
        thread.messages.push(sovra_core::ChatMessage::assistant(
            "a1",
            "Yes, your Raspberry Pi 4 is online at ada@older-pi.local.",
            "Earlier",
            vec![sovra_core::AgUiWidget::RaspberryPi {
                service_id: "older-pi".into(),
                board_id: "pi-4-b".into(),
            }],
        ));
        thread.messages.push(sovra_core::ChatMessage::user(
            "u2",
            "I also have a Raspberry Pi 5.",
            "Earlier",
        ));
        thread.messages.push(sovra_core::ChatMessage::assistant(
            "a2",
            "Your Raspberry Pi 5 is online at sam@newer-pi.local.",
            "Earlier",
            vec![sovra_core::AgUiWidget::RaspberryPi {
                service_id: "newer-pi".into(),
                board_id: "pi-5".into(),
            }],
        ));
        events
            .send_blocking(Event::ChatHistoryLoaded {
                threads: vec![thread],
            })
            .expect("the shell still receives events");
        settle(cx);
        cx.update(|cx| shell.update(cx, |shell, cx| shell.select_thread("pi-chat", cx)));
        settle(cx);
        events
            .send_blocking(Event::Mcp(sovra_core::mcp::McpEvent::Loaded(
                sovra_core::mcp::McpState {
                    services: vec![
                        paired_pi_service("older-pi", "pi-4-b", "older-pi.local", "ada"),
                        paired_pi_service("newer-pi", "pi-5", "newer-pi.local", "sam"),
                    ],
                    notice: None,
                    local_services: Vec::new(),
                },
            )))
            .expect("the shell still receives services");
        settle(cx);
        type_in_chat(
            &shell,
            window.into(),
            "I want to start a new project on it",
            cx,
        );
        cx.update(|cx| {
            assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Code);
            // Nothing was sent to the chat helper.
            assert_eq!(shell.read(cx).workspace().messages.len(), 4);
        });
        assert_eq!(
            take(&commands),
            CodeCommand::SuggestFolder {
                name: "raspberry-pi-project".into(),
            }
        );
        assert_eq!(take(&commands), CodeCommand::Load);
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: Vec::new(),
                sandboxed: false,
            },
            cx,
        );
        deliver(
            &events,
            CodeEvent::FolderSuggested {
                name: "raspberry-pi-project".into(),
                folder: SUGGESTED.into(),
            },
            cx,
        );
        let _ = take_files(&commands);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            // The big title wraps taller than a minimum window at 200% text, so it is
            // read, not scrolled into full view; the page scrolls past it.
            for id in ["code-carried", "code-carried-board", "code-start-here"] {
                reveal(window, "code-workspace-scroll", id, cx);
            }
            assert_eq!(
                window.find("code-start-title").label(),
                Some("Where should this be saved?")
            );
            // It says which board, and that the helper waits to be told what to make.
            assert_eq!(
                window.find("code-carried-board").label(),
                Some(
                    "For your Raspberry Pi 5 at sam@newer-pi.local. You can change this under More."
                )
            );
            assert_eq!(
                window.find("code-carried").label(),
                Some(sovra_core::code::readout::WAITING_TO_BEGIN)
            );
            let pane = window.find("code-workspace-scroll").bounds();
            let board = window.find("code-carried-board").bounds();
            assert!(
                board.left() >= pane.left() - px(1.) && board.right() <= pane.right() + px(1.),
                "{width}@{scale}: the board line exceeds its pane: {board:?} vs {pane:?}"
            );
            window.click("code-start-here", cx);
        })
        .unwrap();
        settle(cx);
        assert!(matches!(
            take(&commands),
            CodeCommand::Open { folder } if folder == SUGGESTED
        ));
        deliver(&events, CodeEvent::Opened(session("n")), cx);
        cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        settle(cx);
        // The new project is for the Pi; there is no request to send yet.
        assert_eq!(
            take(&commands),
            CodeCommand::SetDevice {
                session_id: "n".into(),
                device: Some(sovra_core::code::DeviceTarget {
                    model: "raspberry-pi".into(),
                    address: "sam@newer-pi.local".into(),
                    board: Some("pi-5".into()),
                }),
            }
        );
        let rest: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
            .filter(|command| matches!(command, Command::Code(CodeCommand::Send { .. })))
            .collect();
        assert_eq!(rest.len(), 0, "{rest:?}");
    }
}

/// A text-only mention of an unpaired Pi must not fall back to the only paired
/// Pi and send new work to the wrong computer.
#[gpui_kit::test]
fn an_unpaired_pi_mentioned_in_chat_does_not_bind_the_only_other_paired_pi(
    cx: &mut TestAppContext,
) {
    const SUGGESTED: &str = "/home/me/Sovra Projects/raspberry-pi-project";
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell_entity = None;
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell_entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = shell_entity.unwrap();
    load_skills(&events, cx);
    let mut thread = sovra_core::ChatThread::new("pi-chat", sovra_core::Timestamp(1));
    thread.messages.push(sovra_core::ChatMessage::user(
        "u1",
        "Can you see my Raspberry Pi 4?",
        "Earlier",
    ));
    thread.messages.push(sovra_core::ChatMessage::assistant(
        "a1",
        "Yes, your Raspberry Pi 4 is online at ada@older-pi.local.",
        "Earlier",
        vec![sovra_core::AgUiWidget::RaspberryPi {
            service_id: "older-pi".into(),
            board_id: "pi-4-b".into(),
        }],
    ));
    thread.messages.push(sovra_core::ChatMessage::user(
        "u2",
        "I also have a Raspberry Pi 5.",
        "Earlier",
    ));
    thread.messages.push(sovra_core::ChatMessage::assistant(
        "a2",
        "Your Raspberry Pi 5 is not paired with this computer.",
        "Earlier",
        Vec::new(),
    ));
    events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![thread],
        })
        .expect("the shell still receives events");
    settle(cx);
    cx.update(|cx| shell.update(cx, |shell, cx| shell.select_thread("pi-chat", cx)));
    settle(cx);
    events
        .send_blocking(Event::Mcp(sovra_core::mcp::McpEvent::Loaded(
            sovra_core::mcp::McpState {
                services: vec![paired_pi_service(
                    "older-pi",
                    "pi-4-b",
                    "older-pi.local",
                    "ada",
                )],
                notice: None,
                local_services: Vec::new(),
            },
        )))
        .expect("the shell still receives services");
    settle(cx);

    type_in_chat(
        &shell,
        window.into(),
        "I want to start a new project on it",
        cx,
    );
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Code));
    assert_eq!(
        take(&commands),
        CodeCommand::SuggestFolder {
            name: "raspberry-pi-project".into(),
        }
    );
    assert_eq!(take(&commands), CodeCommand::Load);
    deliver(
        &events,
        CodeEvent::Loaded {
            sessions: Vec::new(),
            sandboxed: false,
        },
        cx,
    );
    deliver(
        &events,
        CodeEvent::FolderSuggested {
            name: "raspberry-pi-project".into(),
            folder: SUGGESTED.into(),
        },
        cx,
    );
    let _ = take_files(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        reveal(window, "code-workspace-scroll", "code-start-here", cx);
        window.click("code-start-here", cx);
    })
    .unwrap();
    settle(cx);
    assert_eq!(
        take(&commands),
        CodeCommand::Open {
            folder: SUGGESTED.into(),
        }
    );
    deliver(&events, CodeEvent::Opened(session("unpaired")), cx);
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    settle(cx);
    assert_eq!(
        take(&commands),
        CodeCommand::SetDevice {
            session_id: "unpaired".into(),
            device: Some(sovra_core::code::DeviceTarget {
                model: "raspberry-pi".into(),
                address: "pi@raspberrypi.local".into(),
                board: None,
            }),
        }
    );
}

fn paired_pi_service(
    id: &str,
    board_id: &str,
    host: &str,
    user: &str,
) -> sovra_core::mcp::McpService {
    let setup = sovra_core::raspberry_pi::PiSetup {
        board_id: board_id.into(),
        host: host.into(),
        user: user.into(),
    };
    sovra_core::mcp::McpService {
        id: id.into(),
        name: id.into(),
        phase: sovra_core::mcp::McpPhase::Connected,
        transport: sovra_core::mcp::McpTransport::Program {
            command: "sovra".into(),
            args: setup.arguments().expect("test Pi setup is valid"),
            env_names: Vec::new(),
            working_dir: None,
        },
        ..sovra_core::mcp::McpService::default()
    }
}

/// Talk that only mentions code stays a chat; asking to go there opens Code.
#[gpui_kit::test]
fn talk_about_code_stays_in_chat_and_asking_for_the_coding_page_opens_it(cx: &mut TestAppContext) {
    let (client, _commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell_entity = None;
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell_entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = shell_entity.unwrap();
    load_skills(&events, cx);
    type_in_chat(
        &shell,
        window.into(),
        "I have a native app built for both phones. I used a mac to build them both",
        cx,
    );
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat));
    type_in_chat(&shell, window.into(), "Take me to the coding page", cx);
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Code));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // Nothing carried: the plain Start page.
        assert!(window.try_find("code-carried").is_none());
        assert_eq!(
            window.find("code-start-title").label(),
            Some("What do you want to build?")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn slash_code_starts_empty_and_a_request_can_keep_working_in_the_open_project(
    cx: &mut TestAppContext,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell_entity = None;
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell_entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = shell_entity.unwrap();
    load_skills(&events, cx);
    // An explanation is a chat answer, not a coding project.
    type_in_chat(&shell, window.into(), "What does this code mean?", cx);
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat));
    // `/code` on its own opens local help & capabilities in Chat; its action opens Code.
    type_in_chat(&shell, window.into(), "/code ", cx);
    cx.update_window(window.into(), |_, window, cx| {
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
        assert!(window.find("chat-skill-help").visible());
        window.click("help-open-action", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Code);
    })
    .unwrap();
    assert_eq!(take(&commands), CodeCommand::Load);
    let last = session("m");
    deliver(
        &events,
        CodeEvent::Loaded {
            sessions: vec![last.clone()],
            sandboxed: false,
        },
        cx,
    );
    assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
    deliver(&events, CodeEvent::Opened(last.clone()), cx);
    let _ = take_files(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("code-start-project").visible());
        assert!(window.try_find("code-carried").is_none());
        assert!(window.try_find("code-keep-working").is_none());
        assert!(window.try_find("code-composer").is_none());
    })
    .unwrap();
    // `/code` with words carries them; one click keeps working in the open project.
    shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
    type_in_chat(
        &shell,
        window.into(),
        "/code Fix the garden club page so the heading says Welcome",
        cx,
    );
    assert_eq!(
        take(&commands),
        CodeCommand::SuggestFolder {
            name: "garden-club-page".into(),
        }
    );
    assert_eq!(take(&commands), CodeCommand::Load);
    deliver(
        &events,
        CodeEvent::Loaded {
            sessions: vec![last.clone()],
            sandboxed: false,
        },
        cx,
    );
    assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
    deliver(&events, CodeEvent::Opened(last), cx);
    let _ = take_files(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        reveal(window, "code-workspace-scroll", "code-keep-working", cx);
        window.click("code-keep-working", cx);
        window.render_frame(cx);
    })
    .unwrap();
    settle(cx);
    assert_eq!(
        take(&commands),
        CodeCommand::Send {
            session_id: "m".into(),
            prompt: "Fix the garden club page so the heading says Welcome".into(),
        }
    );
}

/// A chat window on Code's Start page holding `request`, with the last project
/// (`m`) reopened behind it, as a running app has.
fn held_on_the_start_page(
    request: &str,
    cx: &mut TestAppContext,
) -> (
    gpui_kit::Entity<Shell>,
    gpui_kit::AnyWindowHandle,
    async_channel::Receiver<Command>,
    async_channel::Sender<Event>,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell_entity = None;
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell_entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = shell_entity.expect("the window built its shell");
    load_skills(&events, cx);
    type_in_chat(&shell, window.into(), request, cx);
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Code));
    assert!(matches!(take(&commands), CodeCommand::SuggestFolder { .. }));
    assert_eq!(take(&commands), CodeCommand::Load);
    let last = session("m");
    deliver(
        &events,
        CodeEvent::Loaded {
            sessions: vec![last.clone()],
            sandboxed: false,
        },
        cx,
    );
    assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
    deliver(&events, CodeEvent::Opened(last), cx);
    (shell, window.into(), commands, events)
}

/// Every Code command sent so far that starts the helper on something.
fn started(commands: &async_channel::Receiver<Command>) -> Vec<CodeCommand> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::Code(
                command @ (CodeCommand::Send { .. }
                | CodeCommand::Goal { .. }
                | CodeCommand::RunSlash { .. }),
            ) => Some(command),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn a_project_nobody_chose_never_covers_the_start_page_or_takes_the_request(
    cx: &mut TestAppContext,
) {
    const REQUEST: &str = "Build a website for our garden club";
    let (_shell, window, commands, events) = held_on_the_start_page(REQUEST, cx);
    // More projects open that nobody here chose: the last one again, and another.
    deliver(&events, CodeEvent::Opened(session("m")), cx);
    deliver(&events, CodeEvent::Opened(session("other")), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        reveal(window, "code-workspace-scroll", "code-carried", cx);
        assert!(window.try_find("code-composer").is_none());
        // The person types their own folder.
        reveal(window, "code-workspace-scroll", "code-folder-path", cx);
        window.click("code-folder-path", cx);
        window.input("~/Projects/garden-club", cx);
    })
    .unwrap();
    settle(cx);
    // A suggestion that arrives late never replaces what they typed.
    deliver(
        &events,
        CodeEvent::FolderSuggested {
            name: "website-garden-club".into(),
            folder: "/home/me/Sovra Projects/website-garden-club".into(),
        },
        cx,
    );
    assert_eq!(started(&commands), Vec::new(), "nothing went to a project");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        reveal(window, "code-workspace-scroll", "code-start-here", cx);
        window.click("code-start-here", cx);
    })
    .unwrap();
    settle(cx);
    assert!(matches!(
        take(&commands),
        CodeCommand::OpenTyped { folder } if folder == "~/Projects/garden-club"
    ));
    // The folder they chose opens, and only then does the helper start, there.
    deliver(&events, CodeEvent::Opened(session("n")), cx);
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    settle(cx);
    assert_eq!(
        started(&commands),
        vec![CodeCommand::Send {
            session_id: "n".into(),
            prompt: REQUEST.into(),
        }]
    );
}

#[gpui_kit::test]
fn going_back_from_the_start_page_leaves_the_request_unsent_in_the_open_project(
    cx: &mut TestAppContext,
) {
    let (_shell, window, commands, _events) =
        held_on_the_start_page("Build a website for our garden club", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        open_list(window, cx);
        window.render_frame(cx);
        // New is lit on the Start page; pressing it again goes back to the project.
        window.click("code-new", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-composer").is_some());
    })
    .unwrap();
    settle(cx);
    assert_eq!(
        started(&commands),
        Vec::new(),
        "going back is not choosing that project for the request"
    );
}

#[gpui_kit::test]
fn a_goal_typed_in_chat_asks_where_to_save_it_and_goal_controls_stay_with_the_open_project(
    cx: &mut TestAppContext,
) {
    const GOAL: &str = "Build a deck that explains Sovra";
    let (shell, window, commands, events) = held_on_the_start_page(&format!("/goal {GOAL}"), cx);
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().messages.len(), 0));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // The goal is new work: it waits for its own folder, not in the old project.
        reveal(window, "code-workspace-scroll", "code-carried", cx);
        assert!(window.try_find("code-composer").is_none());
        reveal(window, "code-workspace-scroll", "code-folder-path", cx);
        window.click("code-folder-path", cx);
        window.input("~/Decks/explainer", cx);
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx);
    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(
        !sent
            .iter()
            .any(|command| matches!(command, Command::Code(CodeCommand::Goal { .. }))),
        "the goal did not start in the old project: {sent:?}"
    );
    assert!(sent.iter().any(|command| matches!(
        command,
        Command::Code(CodeCommand::OpenTyped { folder }) if folder == "~/Decks/explainer"
    )));
    deliver(&events, CodeEvent::Opened(session("n")), cx);
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    settle(cx);
    assert_eq!(
        started(&commands),
        vec![CodeCommand::Goal {
            session_id: "n".into(),
            input: GOAL.into(),
        }]
    );
    // Pausing is about the project that is open: no folder is asked for, and the
    // words wait in its box.
    shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
    type_in_chat(&shell, window, "/goal pause", cx);
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Code));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("code-carried").is_none());
        assert!(window.try_find("code-composer").is_some());
    })
    .unwrap();
    settle(cx);
    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(
        !sent.iter().any(|command| matches!(
            command,
            Command::Code(CodeCommand::SuggestFolder { .. } | CodeCommand::Goal { .. })
        )),
        "{sent:?}"
    );
}

#[gpui_kit::test]
fn clicking_the_status_bar_model_opens_where_it_is_chosen(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell_entity = None;
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell_entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = shell_entity.unwrap();
    // From chat the chat model is changed on the Models page.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let model = window.find("status-model");
        assert_eq!(model.role(), Some(gpui_kit::Role::Button));
        // Bottom right of the window; the installed version takes the bottom left.
        assert!(model.bounds().right() > px(1280.) * 0.75);
        assert!(model.bounds().bottom() > px(800.) * 0.9);
        let version = window.find("status-version");
        assert!(version.visible());
        assert!(version.bounds().left() < px(1280.) / 4.);
        assert!(version.bounds().bottom() > px(800.) * 0.9);
        window.click("status-model", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Models));
    // A Code project with its own model is changed under that project's More.
    shell.update(cx, |shell, cx| shell.select_tab(NavTab::Code, cx));
    assert_eq!(take(&commands), CodeCommand::Load);
    let mut own = session("m");
    own.model = Some(ModelKey {
        connection_id: "openrouter".into(),
        model_id: "google/gemini-4-argon".into(),
    });
    deliver(
        &events,
        CodeEvent::Loaded {
            sessions: vec![own.clone()],
            sandboxed: false,
        },
        cx,
    );
    assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
    deliver(&events, CodeEvent::Opened(own), cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("code-more-panel").is_none());
        window.click("status-model", cx);
        window.render_frame(cx);
        assert!(window.find("code-more-panel").visible());
    })
    .unwrap();
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Code));
}

#[gpui_kit::test]
fn the_model_click_never_sends_a_request_held_on_the_start_page(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell_entity = None;
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell_entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = shell_entity.unwrap();
    load_skills(&events, cx);
    type_in_chat(
        &shell,
        window.into(),
        "Build a website for our garden club",
        cx,
    );
    assert!(matches!(take(&commands), CodeCommand::SuggestFolder { .. }));
    assert_eq!(take(&commands), CodeCommand::Load);
    // The last project, with a model of its own, reopens behind the Start page.
    let mut last = session("m");
    last.model = Some(ModelKey {
        connection_id: "openrouter".into(),
        model_id: "google/gemini-4-neon".into(),
    });
    deliver(
        &events,
        CodeEvent::Loaded {
            sessions: vec![last.clone()],
            sandboxed: false,
        },
        cx,
    );
    assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
    deliver(&events, CodeEvent::Opened(last), cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // That project is not where the request goes, so its model is not named.
        assert_ne!(
            window.find("status-model").label(),
            Some("google/gemini-4-neon")
        );
        window.click("status-model", cx);
        window.render_frame(cx);
    })
    .expect("the window is still open");
    settle(cx);
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Models));
    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
        .filter(|command| matches!(command, Command::Code(CodeCommand::Send { .. })))
        .collect();
    assert_eq!(sent.len(), 0, "nothing went to the open project: {sent:?}");
    // Back in Code the request still waits for its folder.
    shell.update(cx, |shell, cx| shell.select_tab(NavTab::Code, cx));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        reveal(window, "code-workspace-scroll", "code-carried", cx);
        assert!(window.try_find("code-composer").is_none());
    })
    .expect("the window is still open");
}

/// The typing area was five stacked rows (goal buttons, the model, four mode buttons,
/// the box, a status line) and More listed four unnamed choices, so the conversation
/// was a sliver between them.
#[gpui_kit::test]
fn the_composer_is_one_box_and_the_conversation_keeps_its_room(cx: &mut TestAppContext) {
    use sovra_core::code::goal::GoalState;
    for (width, height, scale) in [(1280., 820., 100), (760., 820., 100), (1280., 820., 150)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
        let s = session("room");
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![s.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        deliver(
            &events,
            CodeEvent::GoalChanged {
                session_id: s.id.clone(),
                goal: Some(GoalState::new(1, "Build the investor deck ".repeat(30)).unwrap()),
            },
            cx,
        );
        deliver(
            &events,
            CodeEvent::TurnStarted {
                session_id: s.id.clone(),
                prompt: "Build it".into(),
            },
            cx,
        );
        let at = format!("{width}x{height}, {scale}%");
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let composer = window.find("code-composer").bounds();
            let conversation = window.find("code-workspace-scroll").bounds();
            assert!(
                conversation.size.height > composer.size.height * 1.5,
                "the conversation keeps most of the pane at {at}: {conversation:?} vs {composer:?}"
            );
            // The goal is one line, and the mode, the model and Stop share the box's row.
            let goal = window.find("code-goal-status").bounds();
            let pause = window.find("code-goal-pause").bounds();
            assert!(
                goal.size.height < pause.size.height * 1.5,
                "the goal is one line at {at}: {goal:?}"
            );
            let field = window.find("code-composer-box").bounds();
            let chip = window.find("code-mode-chip").bounds();
            let stop = window.find("code-stop").bounds();
            assert!(
                (chip.center().y - stop.center().y).abs() < chip.size.height / 2.,
                "one row inside the box at {at}: {chip:?} vs {stop:?}"
            );
            for id in [
                "code-mode-chip",
                "code-setup-chip",
                "code-stop",
                "code-draft",
            ] {
                let part = window.find(id).bounds();
                assert!(
                    part.left() >= field.left()
                        && part.right() <= field.right()
                        && part.top() >= field.top()
                        && part.bottom() <= field.bottom(),
                    "{id} sits inside the box at {at}: {part:?} in {field:?}"
                );
            }
            // No list of modes until it is asked for; each mode then says what it does.
            assert!(window.try_find("code-modes").is_none());
            window.click("code-mode-chip", cx);
            window.render_frame(cx);
            assert!(window.find("code-modes").visible());
            assert!(
                window
                    .find("code-mode-auto")
                    .label()
                    .is_some_and(|label| label.starts_with("Auto: ")),
                "the list says what Auto does"
            );
            window.click("code-mode-auto", cx);
            window.render_frame(cx);
            assert!(
                window.try_find("code-modes").is_none(),
                "choosing closes the list"
            );
        })
        .unwrap();
        settle(cx);
        assert_eq!(
            take(&commands),
            CodeCommand::SetMode {
                session_id: s.id.clone(),
                mode: PermissionMode::Auto,
            }
        );
        // More names each choice and closes with its own button.
        cx.update_window(window.into(), |_, window, cx| {
            open_more(window, cx);
            for (field, choice) in [
                ("code-model-field", "code-model"),
                ("code-thinking-field", "code-thinking-level"),
                ("code-mode-field", "code-more-mode"),
                ("code-language-field", "code-language"),
            ] {
                if choice == "code-language" {
                    open_advanced(window, "code-strip-scroll", cx);
                }
                reveal(window, "code-strip-scroll", choice, cx);
                let (field, choice) = (window.find(field).bounds(), window.find(choice).bounds());
                // Beside its name where they fit, under it where they don't.
                assert!(
                    field.top() <= choice.top()
                        && choice.bottom() <= field.bottom() + px(1.)
                        && field.left() <= choice.left()
                        && choice.right() <= field.right() + px(1.),
                    "each choice in More sits in its own row at {at}: {field:?} vs {choice:?}"
                );
            }
            reveal(window, "code-strip-scroll", "code-more-close", cx);
            window.click("code-more-close", cx);
            window.render_frame(cx);
            assert!(window.try_find("code-more-panel").is_none());
        })
        .unwrap();
    }
}

/// Who does the coding is one choice under More. Another helper says where it
/// stands in one sentence, offers one button when it is not set up, and brings its
/// own choices in place of Sovra's model and thinking pickers.
#[gpui_kit::test]
fn another_helper_is_chosen_under_more_and_says_where_it_stands_at_every_size(
    cx: &mut TestAppContext,
) {
    use sovra_core::code::engine::{EngineChoice, EngineOption};
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 800., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
        let s = session("helper");
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![s.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        let _ = take_files(&commands);
        // Sovra's own helper: the picker comes first, with Sovra's own choices.
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-composer", "code-setup-chip", cx);
            window.click("code-setup-chip", cx);
            window.render_frame(cx);
            reveal(window, "code-strip-scroll", "code-helper", cx);
            assert!(window.find("code-helper").visible());
            assert_eq!(
                window.find("code-helper").label(),
                Some("Who does the coding: Sovra")
            );
            reveal(window, "code-strip-scroll", "code-model", cx);
            reveal(window, "code-strip-scroll", "code-thinking-level", cx);
            assert!(window.try_find("code-helper-hint").is_none());
        })
        .unwrap();
        // Grok is chosen on a computer that does not have it yet.
        deliver(&events, CodeEvent::EnginesFound { engines: vec![] }, cx);
        deliver(
            &events,
            CodeEvent::EngineChanged {
                session_id: "helper".into(),
                engine: Some("grok".into()),
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-strip-scroll", "code-helper-hint", cx);
            assert_eq!(
                window.find("code-helper-hint").label(),
                Some(
                    "Grok isn't on this computer yet. Sovra can install it with Grok's own installer."
                )
            );
            // Grok installs itself, so Sovra offers to do it: one press, no chat.
            reveal(window, "code-strip-scroll", "code-helper-install", cx);
            assert_eq!(
                window.find("code-helper-install").label(),
                Some("Install Grok")
            );
            assert!(window.try_find("code-helper-setup").is_none());
            // Sovra's model and thinking pickers are gone, not shown switched off.
            assert!(window.try_find("code-model").is_none());
            assert!(window.try_find("code-thinking-level").is_none());
            assert!(window.try_find("code-manage-models").is_none());
            open_advanced(window, "code-strip-scroll", cx);
            reveal(window, "code-strip-scroll", "code-language", cx);
        })
        .unwrap();
        // Once it is on this computer, the button goes and the sentence changes.
        deliver(
            &events,
            CodeEvent::EnginesFound {
                engines: vec!["grok".into()],
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-helper-install").is_none());
            reveal(window, "code-strip-scroll", "code-helper-hint", cx);
            assert!(
                window
                    .find("code-helper-hint")
                    .label()
                    .is_some_and(|label| label.contains("after your first request"))
            );
            assert!(window.try_find("code-helper-choice-1").is_none());
        })
        .unwrap();
        // Its first request brings its own choices, shown in its own words.
        let option = |id: &str, name: &str, current: &str, shown: &str| EngineOption {
            id: id.into(),
            name: name.into(),
            current: current.into(),
            choices: vec![EngineChoice {
                value: current.into(),
                name: shown.into(),
                description: String::new(),
            }],
        };
        deliver(
            &events,
            CodeEvent::EngineOptions {
                session_id: "helper".into(),
                options: vec![
                    option("model", "Model", "grok-4.7", "Grok 4.7"),
                    option("reasoning_effort", "Reasoning Effort", "high", "High"),
                    option("third", "Not shown", "x", "X"),
                ],
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-strip-scroll", "code-helper-choice-1", cx);
            reveal(window, "code-strip-scroll", "code-helper-choice-2", cx);
            // Each setting is named with its current choice, which is how a paired
            // phone lists the project's settings.
            assert_eq!(
                window.find("code-helper").label(),
                Some("Who does the coding: Grok")
            );
            assert_eq!(
                window.find("code-helper-choice-1").label(),
                Some("Model: Grok 4.7")
            );
            assert_eq!(
                window.find("code-helper-choice-2").label(),
                Some("Reasoning Effort: High")
            );
            reveal(window, "code-strip-scroll", "code-helper-hint", cx);
            assert!(
                window
                    .find("code-helper-hint")
                    .label()
                    .is_some_and(|label| label.contains("Sovra's permission setting"))
            );
            // The chip beside the message box names who is coding and its model.
            reveal(window, "code-strip-scroll", "code-more-close", cx);
            window.click("code-more-close", cx);
            window.render_frame(cx);
            reveal(window, "code-composer", "code-setup-chip", cx);
            assert_eq!(
                window.find("code-setup-chip").label(),
                Some("Grok · Grok 4.7")
            );
        })
        .unwrap();
        // Back to Sovra's own helper: its pickers return and the hint goes.
        deliver(
            &events,
            CodeEvent::EngineChanged {
                session_id: "helper".into(),
                engine: None,
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-composer", "code-setup-chip", cx);
            assert_eq!(
                window.find("code-setup-chip").label(),
                Some("Same as chat · Think a little")
            );
            window.click("code-setup-chip", cx);
            window.render_frame(cx);
            reveal(window, "code-strip-scroll", "code-model", cx);
            assert!(window.try_find("code-helper-hint").is_none());
            assert!(window.try_find("code-helper-choice-1").is_none());
        })
        .unwrap();
    }
}

/// A helper that is not on this computer is installed with one press under More:
/// the button says what it does, shows that it is working, says plainly when it
/// failed and offers another try, and goes away once the helper is here. A helper
/// that needs more than its own installer is set up in chat instead.
#[gpui_kit::test]
fn a_missing_helper_is_installed_with_one_press_at_every_size(cx: &mut TestAppContext) {
    use sovra_core::code::engine::EngineInstall;
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 800., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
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
        let s = session("install");
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![s.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        let _ = take_files(&commands);
        deliver(&events, CodeEvent::EnginesFound { engines: vec![] }, cx);
        deliver(
            &events,
            CodeEvent::EngineChanged {
                session_id: "install".into(),
                engine: Some("opencode".into()),
            },
            cx,
        );
        // One press starts the install.
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-composer", "code-setup-chip", cx);
            window.click("code-setup-chip", cx);
            window.render_frame(cx);
            reveal(window, "code-strip-scroll", "code-helper-install", cx);
            assert_eq!(
                window.find("code-helper-install").label(),
                Some("Install OpenCode")
            );
            window.click("code-helper-install", cx);
            window.render_frame(cx);
        })
        .unwrap();
        assert_eq!(
            take(&commands),
            CodeCommand::InstallEngine {
                engine: "opencode".into()
            }
        );
        // While it works the button says so and cannot be pressed twice.
        deliver(
            &events,
            CodeEvent::EngineInstall {
                engine: "opencode".into(),
                install: Some(EngineInstall::Installing),
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-strip-scroll", "code-helper-install", cx);
            let button = window.find("code-helper-install");
            assert_eq!(button.label(), Some("Installing…"));
            assert_eq!(button.disabled(), Some(true));
            reveal(window, "code-strip-scroll", "code-helper-hint", cx);
            assert_eq!(
                window.find("code-helper-hint").label(),
                Some("Installing OpenCode with its own installer. This takes about a minute.")
            );
        })
        .unwrap();
        // A failure says why in the installer's words and offers another try.
        deliver(
            &events,
            CodeEvent::EngineInstall {
                engine: "opencode".into(),
                install: Some(EngineInstall::Failed(
                    "curl: (6) Could not resolve host".into(),
                )),
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-strip-scroll", "code-helper-hint", cx);
            assert_eq!(
                window.find("code-helper-hint").label(),
                Some("OpenCode couldn't be installed: curl: (6) Could not resolve host")
            );
            reveal(window, "code-strip-scroll", "code-helper-install", cx);
            let button = window.find("code-helper-install");
            assert_eq!(button.label(), Some("Try again"));
            assert_ne!(button.disabled(), Some(true));
        })
        .unwrap();
        // Installed: the button goes and the helper is ready for its first request.
        deliver(
            &events,
            CodeEvent::EngineInstall {
                engine: "opencode".into(),
                install: None,
            },
            cx,
        );
        deliver(
            &events,
            CodeEvent::EnginesFound {
                engines: vec!["opencode".into()],
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-helper-install").is_none());
            reveal(window, "code-strip-scroll", "code-helper-hint", cx);
            assert!(
                window
                    .find("code-helper-hint")
                    .label()
                    .is_some_and(|label| label.contains("after your first request"))
            );
        })
        .unwrap();
        // Claude starts through Node.js, which one installer cannot promise: it is
        // set up in chat, with its own button.
        deliver(
            &events,
            CodeEvent::EngineChanged {
                session_id: "install".into(),
                engine: Some("claude".into()),
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-strip-scroll", "code-helper-setup", cx);
            assert_eq!(
                window.find("code-helper-setup").label(),
                Some("Set up Claude")
            );
            assert!(window.try_find("code-helper-install").is_none());
        })
        .unwrap();
    }
}

#[path = "code_change_while_running.rs"]
mod code_change_while_running;
#[path = "code_chat_look.rs"]
mod code_chat_look;
#[path = "code_more.rs"]
mod code_more;
