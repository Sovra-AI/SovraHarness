//! Native Code controls exercise real input and asynchronous acknowledgements.

use super::knowledge_profile::settle;
use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ScrollDelta, Styled as _, TestAppContext, point, px, size};
use sovra_core::{
    Command, Event, NavTab,
    code::{
        CallKind, CallState, CodeAnswer, CodeCall, CodeCommand, CodeEvent, CodeSessionSummary,
        FileChange, PermissionMode,
    },
    models::InterfaceScale,
};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

pub(super) fn take(commands: &async_channel::Receiver<Command>) -> CodeCommand {
    std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|command| match command {
            // The Files pane asks for the project folder on its own when a session
            // opens; tests about other controls look past that.
            Command::Code(CodeCommand::ListFolder { .. }) => None,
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
                | CodeCommand::FindFiles { .. }),
            ) => Some(command),
            _ => None,
        })
        .collect()
}

/// Opens the More strip (permissions, model, name, git) when it isn't open yet.
pub(super) fn open_more(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    if window.try_find("code-more-panel").is_none() {
        window.click("code-more", cx);
        window.render_frame(cx);
    }
}

pub(super) fn enter_chat(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    window.render_frame(cx);
    if window.try_find("code-enter-environment").is_some() {
        reveal(
            window,
            "code-workspace-scroll",
            "code-enter-environment",
            cx,
        );
        window.click("code-enter-environment", cx);
        window.render_frame(cx);
        window.click("code-show-chat", cx);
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
        model: Some(sovra_core::models::ModelKey {
            connection_id: "test-provider".into(),
            model_id: "test-model".into(),
        }),
        draft: String::new(),
        archived: false,
        device: None,
    }
}

pub(super) fn reveal(
    window: &mut gpui_kit::Window,
    pane: &'static str,
    id: &str,
    cx: &mut gpui_kit::App,
) {
    for _ in 0..200 {
        window.render_frame(cx);
        let bounds = window.find(pane).bounds();
        if let Some(element) = window.try_find(id.to_owned()) {
            let target = element.bounds();
            assert!(
                target.left() >= bounds.left() - px(1.)
                    && target.right() <= bounds.right() + px(1.),
                "{id} exceeds its pane: {target:?} vs {bounds:?}"
            );
            if element.visible()
                && target.top() >= bounds.top() - px(1.)
                && target.bottom() <= bounds.bottom() + px(1.)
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
    panic!(
        "{id} could not be reached in {pane}: pane {:?}, target {:?}, window {:?}",
        window.find(pane).bounds(),
        window
            .try_find(id.to_owned())
            .map(|e| (e.bounds(), e.visible())),
        window.viewport_size()
    );
}

#[gpui_kit::test]
fn code_project_path_fallback_opens_retries_and_cancels_at_every_size(cx: &mut TestAppContext) {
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
                reveal(
                    window,
                    "code-workspace-scroll",
                    "code-enter-folder-path",
                    cx,
                );
                window.click("code-enter-folder-path", cx);
                reveal(window, "code-workspace-scroll", "code-open-folder-path", cx);
                assert_eq!(window.find("code-open-folder-path").disabled(), Some(true));
                reveal(window, "code-workspace-scroll", "code-folder-path", cx);
                window.click("code-folder-path", cx);
                window.input("/test/Thai garden 🌱", cx);
                window.press("enter", cx);
            })
            .unwrap();
            let open = CodeCommand::Open {
                folder: "/test/Thai garden 🌱".into(),
            };
            assert_eq!(take(&commands), open);
            assert!(!cx.did_prompt_for_paths());
            deliver(
                &events,
                CodeEvent::Error("Choose a folder that exists.".into()),
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click("code-retry", cx);
            })
            .unwrap();
            assert_eq!(take(&commands), open);
            deliver(&events, CodeEvent::Opened(session("opened")), cx);
            assert_eq!(
                take_files(&commands),
                vec![CodeCommand::ListFolder {
                    session_id: "opened".into(),
                    path: String::new(),
                }]
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.try_find("code-folder-path").is_none());
                reveal(
                    window,
                    "code-workspace-scroll",
                    "code-enter-folder-path",
                    cx,
                );
                window.click("code-enter-folder-path", cx);
                reveal(
                    window,
                    "code-workspace-scroll",
                    "code-cancel-folder-path",
                    cx,
                );
                window.click("code-cancel-folder-path", cx);
                window.render_frame(cx);
                assert!(window.try_find("code-folder-path").is_none());
            })
            .unwrap();
            assert!(commands.try_recv().is_err());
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
        enter_chat(window, cx);
        reveal(window, "code-composer", "code-draft", cx);
        window.click("code-draft", cx);
        window.input("First", cx);
    })
    .unwrap();
    // Separate updates, like real keystrokes: a change event carries no text, so
    // edits made in one update would both be read back as the final value.
    cx.update_window(window.into(), |_, window, cx| {
        enter_chat(window, cx);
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
        enter_chat(window, cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("code-draft-status").label(),
            Some("Saving draft")
        );
        reveal(window, "code-composer", "code-copy-draft", cx);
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
        enter_chat(window, cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("code-draft-status").label(),
            Some("Draft could not be saved")
        );
        window.click("code-toggle-sessions", cx);
        reveal(window, "code-session-list", "code-session-b", cx);
        window.click("code-session-b", cx);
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
        enter_chat(window, cx);
        reveal(window, "code-composer", "code-copy-draft", cx);
        window.click("code-copy-draft", cx);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "Other task"
        );
        window.click("code-toggle-sessions", cx);
        reveal(window, "code-session-list", "code-session-a", cx);
        window.click("code-session-a", cx);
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
        enter_chat(window, cx);
        reveal(window, "code-composer", "code-copy-draft", cx);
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
        // A new session offers one-click examples that send straight away.
        cx.update_window(window.into(), |_, window, cx| {
            enter_chat(window, cx);
            reveal(window, "code-workspace-scroll", "code-example-0", cx);
            window.click("code-example-0", cx);
        })
        .unwrap();
        assert!(matches!(
            take(&commands),
            CodeCommand::Send { session_id, prompt } if session_id == s.id && prompt.starts_with("Explain")
        ));
        while commands.try_recv().is_ok() {}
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
            enter_chat(window, cx);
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
        cx.update_window(window.into(), |_, window, cx| {
            enter_chat(window, cx);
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
            enter_chat(window, cx);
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
            enter_chat(window, cx);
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
        while commands.try_recv().is_ok() {}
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
            enter_chat(window, cx);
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
            enter_chat(window, cx);
            window.render_frame(cx);
            assert!(window.try_find("code-question-skip".to_owned()).is_none());
        })
        .unwrap();

        deliver(&events, ask("q-2"), cx);
        deliver(&events, card("q-2"), cx);
        cx.update_window(window.into(), |_, window, cx| {
            enter_chat(window, cx);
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
        // the Files button and opens them as an overlay.
        let wide = width >= 1600.;
        cx.update_window(window.into(), |_, window, cx| {
            enter_chat(window, cx);
            window.render_frame(cx);
            assert_eq!(window.try_find("code-files").is_some(), wide);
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
            enter_chat(window, cx);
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
            enter_chat(window, cx);
            window.render_frame(cx);
            reveal(window, "code-editor-pane", "code-editor", cx);
            assert!(window.find("code-editor").visible());
            reveal(window, "code-editor-pane", "code-file-tab-src/main.rs", cx);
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
            reveal(
                window,
                "code-editor-pane",
                "code-file-tab-close-src/main.rs",
                cx,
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
            enter_chat(window, cx);
            window.render_frame(cx);
            assert!(window.try_find("code-editor").is_none());
            assert!(window.find("code-editor-pane").visible());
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
        cx.update_window(window.into(), |_, window, cx| {
            enter_chat(window, cx);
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
fn setup_is_only_folder_model_and_enter_at_every_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (client, _commands, events) = Client::loopback();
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
            let mut project = session("setup");
            project.folder = "/test/garden".into();
            project.model = None;
            deliver(
                &events,
                CodeEvent::Loaded {
                    sessions: Vec::new(),
                    sandboxed: false,
                },
                cx,
            );
            deliver(&events, CodeEvent::Opened(project.clone()), cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                for absent in [
                    "code-send",
                    "code-mode",
                    "code-device",
                    "code-rename",
                    "code-archive",
                    "code-deploy",
                ] {
                    assert!(
                        window.try_find(absent).is_none(),
                        "{absent} must not be in setup"
                    );
                }
                reveal(window, "code-workspace-scroll", "code-start-project", cx);
                reveal(window, "code-workspace-scroll", "code-model", cx);
                reveal(
                    window,
                    "code-workspace-scroll",
                    "code-enter-environment",
                    cx,
                );
                assert_eq!(window.find("code-enter-environment").disabled(), Some(true));
            })
            .unwrap();
            deliver(
                &events,
                CodeEvent::ModelChanged {
                    session_id: project.id.clone(),
                    model: session("configured").model,
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                reveal(
                    window,
                    "code-workspace-scroll",
                    "code-enter-environment",
                    cx,
                );
                window.click("code-enter-environment", cx);
            })
            .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.find("code-editor-pane").visible());
                let action = window.find("code-toggle-output").bounds();
                let mut recipe = design::button("geometry", "", cx);
                let padding = &recipe.style().padding;
                let horizontal = padding
                    .left
                    .unwrap_or_default()
                    .to_pixels(action.size.width.into(), window.rem_size())
                    + padding
                        .right
                        .unwrap_or_default()
                        .to_pixels(action.size.width.into(), window.rem_size());
                assert!(
                    action.size.width - horizontal
                        >= design::tokens(cx)
                            .layout
                            .icon_medium
                            .to_pixels(window.rem_size()),
                    "toolbar padding must leave room for the icon"
                );
                if width > 2000. {
                    assert!(window.find("code-files").visible());
                    assert!(window.find("code-helper-pane").visible());
                } else {
                    window.click("code-toggle-files", cx);
                    window.render_frame(cx);
                    assert!(window.find("code-files").visible());
                    window.click("code-close-files", cx);
                }
                window.click("code-show-chat", cx);
                window.render_frame(cx);
                assert!(window.find("code-helper-pane").visible());
                reveal(window, "code-composer", "code-send", cx);
                window.click("code-toggle-output", cx);
                window.render_frame(cx);
                assert!(window.find("code-output-panel").visible());
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn editor_keeps_unsaved_tabs_and_refuses_to_discard_without_confirmation(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(2560.), px(1440.)), |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Code, cx);
            shell
        });
        Root::new(shell, window, cx)
    });
    let project = session("edit");
    deliver(
        &events,
        CodeEvent::Loaded {
            sessions: Vec::new(),
            sandboxed: false,
        },
        cx,
    );
    deliver(&events, CodeEvent::Opened(project.clone()), cx);
    cx.update_window(window.into(), |_, window, cx| enter_chat(window, cx))
        .unwrap();
    settle(cx);
    let opened = |path: &str, text: &str| CodeEvent::FileOpened {
        session_id: project.id.clone(),
        path: path.into(),
        text: text.into(),
    };
    deliver(&events, opened("a.txt", "original"), cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("code-editor", cx);
        window.press(
            if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            },
            cx,
        );
        window.input("my edits", cx);
    })
    .unwrap();
    settle(cx);
    deliver(&events, opened("b.txt", "second"), cx);
    deliver(&events, opened("a.txt", "changed externally"), cx);
    while commands.try_recv().is_ok() {}
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-file-tab-close-a.txt").disabled(),
            Some(true)
        );
        window.click("code-save-file", cx);
    })
    .unwrap();
    assert_eq!(
        take(&commands),
        CodeCommand::SaveFile {
            session_id: project.id.clone(),
            path: "a.txt".into(),
            expected: "original".into(),
            text: "my edits".into()
        }
    );
    deliver(
        &events,
        CodeEvent::FileFailed {
            session_id: project.id.clone(),
            path: "a.txt".into(),
            message: "Changed on disk".into(),
        },
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("code-editor-error").visible());
        window.click("code-reload-file", cx);
        window.render_frame(cx);
        assert!(window.find("code-discard-confirmation").visible());
        window.click("code-cancel-reload", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-discard-confirmation").is_none());
        window.click("code-reload-file", cx);
        window.render_frame(cx);
        window.click("code-discard-reload", cx);
    })
    .unwrap();
    assert_eq!(
        take(&commands),
        CodeCommand::OpenFile {
            session_id: project.id.clone(),
            path: "a.txt".into()
        }
    );
    deliver(&events, opened("a.txt", "changed externally"), cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("code-save-file").disabled(), Some(true));
        window.click("code-file-tab-close-a.txt", cx);
    })
    .unwrap();
    assert_eq!(
        take(&commands),
        CodeCommand::CloseFile {
            session_id: project.id,
            path: "a.txt".into(),
        }
    );
}
