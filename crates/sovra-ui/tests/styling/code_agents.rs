//! Many coding agents on one page: the list says which ones need the person, a step
//! is answered without opening its agent, a new one starts from one box, and the
//! message box takes the height it is dragged to.

use super::code_workspace::{deliver, open_list, reveal, take};
use super::knowledge_profile::settle;
use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext, point, px, size};
use sovra_core::{
    Command, Event, NavTab,
    code::{
        AgentStart, CallKind, CallState, CodeAnswer, CodeCall, CodeCommand, CodeEvent,
        CodeSessionSummary, FileChange, PermissionMode,
        question::{QuestionOption, QuestionPrompt, QuestionReply},
    },
    models::{InterfaceScale, ModelCommand},
};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

const SIZES: [(f32, f32, u16); 4] = [
    (640., 420., 100),
    (1280., 820., 100),
    (2560., 1440., 100),
    (640., 420., 200),
];
const PROJECT: &str = "/projects/garden";

struct Desk {
    window: AnyWindowHandle,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
}

fn agent(id: &str, title: &str, engine: Option<&str>) -> CodeSessionSummary {
    CodeSessionSummary {
        thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
        engine: engine.map(Into::into),
        agent: None,
        id: id.into(),
        title: title.into(),
        folder: PROJECT.into(),
        mode: PermissionMode::Manual,
        model: None,
        draft: String::new(),
        archived: false,
        device: None,
        language: None,
        worktree_root: None,
        project: None,
    }
}

fn step(call: &str, summary: &str) -> CodeCall {
    CodeCall {
        call_id: call.into(),
        kind: CallKind::Command,
        summary: summary.into(),
        state: CallState::Asking,
        note: None,
        output: String::new(),
        change: None,
        more_changes: Vec::new(),
    }
}

/// Two agents on one project; the first is open.
fn desk(cx: &mut TestAppContext, (width, height, scale): (f32, f32, u16)) -> Desk {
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
    let desk = Desk {
        window: window.into(),
        commands,
        events,
    };
    assert_eq!(take(&desk.commands), CodeCommand::Load);
    let sessions = vec![
        agent("one", "Fix the login page", Some("claude")),
        agent("two", "Write the tests", Some("codex")),
    ];
    desk.deliver(
        CodeEvent::Loaded {
            sessions: sessions.clone(),
            sandboxed: false,
        },
        cx,
    );
    desk.deliver(
        CodeEvent::EnginesFound {
            engines: vec!["claude".into(), "codex".into()],
        },
        cx,
    );
    assert!(matches!(take(&desk.commands), CodeCommand::Resume { .. }));
    desk.deliver(CodeEvent::Opened(sessions[0].clone()), cx);
    desk.drain();
    desk
}

impl Desk {
    fn deliver(&self, event: CodeEvent, cx: &mut TestAppContext) {
        deliver(&self.events, event, cx);
    }

    fn drain(&self) -> Vec<Command> {
        std::iter::from_fn(|| self.commands.try_recv().ok()).collect()
    }

    fn starts(&self, id: &str, cx: &mut TestAppContext) {
        self.deliver(
            CodeEvent::TurnStarted {
                session_id: id.into(),
                prompt: "Go".into(),
            },
            cx,
        );
    }

    fn asks(&self, id: &str, call: CodeCall, cx: &mut TestAppContext) {
        self.deliver(
            CodeEvent::Call {
                session_id: id.into(),
                call,
            },
            cx,
        );
    }

    fn draw<T>(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> T,
    ) -> T {
        let value = cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                act(window, cx)
            })
            .expect("the window is open");
        settle(cx);
        value
    }
}

/// The Agents page, from the bar or, in a narrow window, from the list.
fn show_all(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    if window.try_find("code-agents-open").is_some() {
        window.click("code-agents-open", cx);
    } else {
        open_list(window, cx);
        reveal(window, "code-session-list", "code-all-agents", cx);
        window.click("code-all-agents", cx);
    }
    window.render_frame(cx);
}

#[gpui_kit::test]
fn an_agent_that_waits_is_answered_from_the_agents_page_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let desk = desk(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.starts("two", cx);
            desk.asks("two", step("c1", "Run the tests: cargo test"), cx);
            desk.drain();
            desk.draw(cx, |window, cx| {
                show_all(window, cx);
                assert_eq!(
                    window.find("code-agents-summary").label(),
                    Some("1 needs you"),
                    "the page says someone is waiting at {at:?}"
                );
                reveal(window, "code-agents", "code-agent-allow-card-two", cx);
                assert_eq!(
                    window.find("code-agent-allow-card-two").label(),
                    Some("Allow: Run the tests: cargo test, for Write the tests"),
                );
                window.click("code-agent-allow-card-two", cx);
            });
            assert_eq!(
                take(&desk.commands),
                CodeCommand::Answer {
                    session_id: "two".into(),
                    call_id: "c1".into(),
                    answer: CodeAnswer::Allow,
                }
            );
        }
    }
}

#[gpui_kit::test]
fn a_question_is_answered_with_one_press(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[2]);
    desk.starts("two", cx);
    desk.deliver(
        CodeEvent::Question {
            session_id: "two".into(),
            call_id: "q1".into(),
            questions: Some(vec![QuestionPrompt {
                header: "Colour".into(),
                question: "Which colour should the button be?".into(),
                options: vec![
                    QuestionOption {
                        label: "Green".into(),
                        description: "Like the logo".into(),
                    },
                    QuestionOption {
                        label: "Blue".into(),
                        description: "Like the links".into(),
                    },
                ],
                multiple: false,
            }]),
        },
        cx,
    );
    desk.drain();
    desk.draw(cx, |window, cx| {
        // The list at the left answers it too.
        window.click("code-agent-answer-rail-two-0", cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::AnswerQuestion {
            session_id: "two".into(),
            call_id: "q1".into(),
            reply: QuestionReply::Answered(vec![vec!["Green".into()]]),
        }
    );
}

#[gpui_kit::test]
fn a_new_agent_starts_from_one_box_and_gets_its_own_copy_when_one_is_busy(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        // Someone is at work in the project, and it is kept in git.
        desk.deliver(git_status("one"), cx);
        desk.starts("one", cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            show_all(window, cx);
            reveal(window, "code-agents", "code-agents-new", cx);
            window.click("code-agents-new", cx);
            window.render_frame(cx);
            window.input("Add a photo page", cx);
            reveal(window, "code-new-agent", "code-new-agent-who-codex", cx);
            window.click("code-new-agent-who-codex", cx);
            reveal(window, "code-new-agent", "code-new-agent-copy-hint", cx);
            assert!(
                window
                    .find("code-new-agent-copy-hint")
                    .label()
                    .is_some_and(|hint| hint.contains("separate copy")),
                "the copy is on by itself at {at:?}"
            );
            reveal(window, "code-new-agent", "code-new-agent-start", cx);
            window.click("code-new-agent-start", cx);
        });
        assert_eq!(
            take(&desk.commands),
            CodeCommand::StartAgent(AgentStart {
                folder: PROJECT.into(),
                prompt: "Add a photo page".into(),
                engine: Some("codex".into()),
                mode: PermissionMode::Manual,
                own_copy: true,
            })
        );
        // It could not start: the words come back and the reason is said.
        desk.deliver(
            CodeEvent::AgentNotStarted {
                title: "Add a photo page".into(),
                message: "The disk is full.".into(),
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            reveal(window, "code-new-agent", "code-new-agent-problem", cx);
            assert!(
                window.try_find("code-error").is_none(),
                "the reason is said once, beside the box, at {at:?}"
            );
            reveal(window, "code-new-agent", "code-new-agent-start", cx);
            window.click("code-new-agent-start", cx);
        });
        assert!(matches!(
            take(&desk.commands),
            CodeCommand::StartAgent(start) if start.prompt == "Add a photo page"
        ));
        desk.deliver(
            CodeEvent::Opened(agent("three", "Add a photo page", Some("codex"))),
            cx,
        );
        desk.draw(cx, |window, _| {
            assert!(
                window.try_find("code-new-agent").is_none()
                    && window.try_find("code-composer").is_some(),
                "a started agent is shown at {at:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn the_first_agent_is_given_its_folder_on_the_same_page(cx: &mut TestAppContext) {
    for at in SIZES {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(at.2), cx);
        });
        let window = cx.open_window(size(px(at.0), px(at.1)), |window, cx| {
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(0, window, cx);
                shell.select_tab(NavTab::Code, cx);
                shell
            });
            Root::new(shell, window, cx)
        });
        let desk = Desk {
            window: window.into(),
            commands,
            events,
        };
        desk.deliver(
            CodeEvent::Loaded {
                sessions: Vec::new(),
                sandboxed: false,
            },
            cx,
        );
        desk.drain();
        desk.draw(cx, |window, cx| {
            show_all(window, cx);
            reveal(window, "code-agents", "code-agents-new", cx);
            window.click("code-agents-new", cx);
            window.render_frame(cx);
            window.input("Make a shop page", cx);
            reveal(window, "code-new-agent", "code-new-agent-path", cx);
            window.click("code-new-agent-path", cx);
            window.input("~/Projects/shop", cx);
            window.render_frame(cx);
            reveal(window, "code-new-agent", "code-new-agent-start", cx);
            window.click("code-new-agent-start", cx);
        });
        assert!(
            desk.drain().iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::StartAgent(AgentStart { folder, prompt, own_copy: false, .. }))
                    if folder == "~/Projects/shop" && prompt == "Make a shop page"
            )),
            "it starts in the typed folder at {at:?}"
        );
    }
}

fn git_status(id: &str) -> CodeEvent {
    CodeEvent::Git {
        session_id: id.into(),
        status: Some(sovra_core::code::GitStatus {
            branch: Some("main".into()),
            ..Default::default()
        }),
    }
}

/// The shortcut Code binds for `key`.
fn shortcut(key: &str) -> String {
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    format!("{modifier}-shift-{key}")
}

#[gpui_kit::test]
fn shortcuts_still_work_after_the_agents_page_opens_from_the_keyboard(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[1]);
    // One key press per step, as in the app: what Sovra does after a page is drawn
    // happens between them.
    desk.draw(cx, |window, cx| {
        window.click("code-draft", cx);
        window.press(&shortcut("a"), cx);
        assert!(
            window.try_find("code-agents-title").is_some(),
            "the Agents page opened"
        );
    });
    // The message box that had the keyboard is gone; the next shortcut must not be.
    desk.draw(cx, |window, cx| {
        window.press(&shortcut("n"), cx);
        assert!(
            window.try_find("code-new-agent-title").is_some(),
            "New agent opened from the Agents page"
        );
    });
}

#[gpui_kit::test]
fn shortcuts_work_as_soon_as_code_is_opened_from_another_page(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[1]);
    desk.draw(cx, |window, cx| window.click("nav-chat", cx));
    desk.draw(cx, |window, cx| window.click("nav-code", cx));
    // Nothing in Code has been clicked.
    desk.draw(cx, |window, cx| {
        window.press(&shortcut("n"), cx);
        assert!(
            window.try_find("code-new-agent-title").is_some(),
            "New agent opened straight after arriving on Code"
        );
    });
}

#[gpui_kit::test]
fn shortcuts_still_work_after_the_terminal_is_closed(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[1]);
    desk.draw(cx, |window, cx| window.click("code-console-open", cx));
    // The terminal takes the keyboard, then goes away with it.
    desk.draw(cx, |window, cx| window.click("code-console-open", cx));
    desk.draw(cx, |window, cx| {
        assert!(window.try_find("code-console-panel").is_none(), "closed");
        window.press(&shortcut("n"), cx);
        assert!(
            window.try_find("code-new-agent-title").is_some(),
            "New agent opened after the terminal closed"
        );
    });
}

#[gpui_kit::test]
fn the_message_box_is_dragged_taller_and_keeps_its_size(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[1]);
    let before = desk.draw(cx, |window, cx| {
        let edge = window.find("code-composer-resize").bounds().center();
        let before = window.find("code-draft").bounds().size.height;
        window.drag(edge, point(edge.x, edge.y - px(100.)), cx);
        before
    });
    let saved = desk.drain().into_iter().find_map(|command| match command {
        Command::Models(ModelCommand::SetCodeBoxLines { lines }) => Some(lines),
        _ => None,
    });
    assert_eq!(
        saved,
        Some(Some(7)),
        "five more lines of 20 pixels than the two it had"
    );
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        let after = window.find("code-draft").bounds().size.height;
        assert!(
            after > before + px(80.),
            "the box grew with the drag: {before:?} to {after:?}"
        );
        assert!(window.find("code-mode-chip").visible() && window.find("code-send").visible());
        window.double_click("code-composer-resize", cx);
        window.render_frame(cx);
        let reset = window.find("code-draft").bounds().size.height;
        assert!((reset - before).abs() < px(1.), "it follows its text again");
    });
}

#[gpui_kit::test]
fn settings_stand_beside_the_conversation_where_there_is_room(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[2]);
    desk.draw(cx, |window, cx| {
        let before = window.find("code-workspace-scroll").bounds().size.height;
        window.click("code-more", cx);
        window.render_frame(cx);
        let settings = window.find("code-more-panel").bounds();
        let conversation = window.find("code-workspace-scroll").bounds();
        assert!(
            settings.left() >= conversation.right() - px(1.),
            "{settings:?} vs {conversation:?}"
        );
        assert!(
            (conversation.size.height - before).abs() < px(1.),
            "the conversation is not pushed down"
        );
    });
}

#[gpui_kit::test]
fn a_finished_copy_is_brought_in_from_its_conversation(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        let copy = CodeSessionSummary {
            folder: "/projects/garden-copy".into(),
            worktree_root: Some("/projects/garden-copy".into()),
            project: Some(PROJECT.into()),
            ..agent("three", "Add a photo page", Some("codex"))
        };
        desk.deliver(CodeEvent::Opened(copy), cx);
        // Two agents changed the same page; the one in its own copy is open.
        for id in ["two", "three"] {
            desk.starts(id, cx);
            let change = FileChange::between("src/page.rs", None, "fn page() {}\n");
            desk.asks(
                id,
                CodeCall {
                    kind: CallKind::Change,
                    state: CallState::Done,
                    change: Some(change),
                    ..step("w1", "Wrote src/page.rs")
                },
                cx,
            );
        }
        desk.draw(cx, |window, _| {
            assert!(
                window.try_find("code-bring-in-open-three").is_none(),
                "not while it works"
            );
        });
        desk.deliver(
            CodeEvent::TurnEnded {
                session_id: "three".into(),
                error: None,
                undoable: true,
            },
            cx,
        );
        desk.drain();
        desk.draw(cx, |window, cx| {
            assert_eq!(
                window.find("code-shared-files").label(),
                Some("“Write the tests” also changed src/page.rs."),
            );
            reveal(
                window,
                "code-workspace-scroll",
                "code-bring-in-open-three",
                cx,
            );
            window.click("code-bring-in-open-three", cx);
        });
        assert!(
            desk.drain().contains(&Command::Code(CodeCommand::BringIn {
                session_id: "three".into()
            })),
            "at {at:?}"
        );
        // Refused: the reason stands beside the button, here and on the agent's card.
        let why = "The project has a merge that isn't finished. Finish it or cancel it there, then bring this in.";
        desk.deliver(
            CodeEvent::GitFailed {
                session_id: "three".into(),
                message: why.into(),
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            // Read, not scrolled to: at the smallest window with large text the
            // sentence is taller than the pane it scrolls in.
            assert_eq!(
                window.find("code-bring-in-problem-open-three").label(),
                Some(why),
                "at {at:?}"
            );
            show_all(window, cx);
            assert_eq!(
                window.find("code-bring-in-problem-card-three").label(),
                Some(why),
                "at {at:?}"
            );
        });
    }
}
