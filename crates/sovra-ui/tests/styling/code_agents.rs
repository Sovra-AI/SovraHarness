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

/// The next Code command, looking past what the page asks for on its own: the
/// project's folder, and the saved conversation of an agent whose pane shows.
fn take(commands: &async_channel::Receiver<Command>) -> CodeCommand {
    std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|command| match command {
            Command::Code(CodeCommand::ListFolder { .. } | CodeCommand::Peek { .. }) => None,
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
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.draw(cx, |window, cx| {
                show_panes(window, cx);
                let page = window.find("code-agents").bounds();
                let places = pane_places(window);
                for (id, place) in &places {
                    assert!(
                        place.left() >= page.left() - px(1.)
                            && place.right() <= page.right() + px(1.),
                        "pane {id} stays inside the page at {at:?}: {place:?} vs {page:?}"
                    );
                }
                let Some(columns) = columns else {
                    assert_eq!(places.len(), 1, "one pane is open at {at:?}: {places:?}");
                    assert_eq!(places[0].0, "one", "the agent the person came from");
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
                assert_eq!(places.len(), 5, "every agent has a pane at {at:?}");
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
            Some("Agent 4, Claude, Add a photo page: Needs you")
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
    assert!(asked(&desk.drain()).is_empty(), "asked once per agent");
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
                "the Agents page stays in front at {at:?}"
            );
        });
        let sent = desk.drain();
        assert!(
            sent.contains(&Command::Code(CodeCommand::Send {
                session_id: "two".into(),
                prompt: "Use the staging server".into(),
            })),
            "the message goes to agent two at {at:?}: {sent:?}"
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
            "no other agent is opened or written to at {at:?}: {sent:?}"
        );
    }
}

#[gpui_kit::test]
fn the_whole_waiting_step_is_shown_and_allowed_on_its_pane(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[1]);
    let long = format!(
        "git push origin agent/tidy {}",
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
                "the Agents page opened at {at:?}"
            );
            assert!(
                focused(window, "three"),
                "agent 3 has the keyboard at {at:?}"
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
                Some("There is no agent 8.")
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
        "typed and sent to the agent whose pane had the keyboard"
    );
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
            "Enter opens agent 2 at {at:?}"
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
                "Esc comes back to the Agents page at {at:?}"
            );
            assert!(focused(window, "two"), "to the same pane at {at:?}");
        });
    }
}

#[gpui_kit::test]
fn the_list_shows_each_agents_number_and_who_does_its_work(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[2]);
    desk.starts("three", cx);
    desk.draw(cx, |window, cx| {
        open_list(window, cx);
        assert_eq!(
            window.find("code-session-number-three").label(),
            Some("Agent 3")
        );
        assert_eq!(
            window.find("code-session-number-five").label(),
            Some("Agent 5")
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
            "a number key still goes to its agent"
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
            "an agent at work is stopped first"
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
        "an agent that waits for an answer can be stopped from its pane"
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
            "one agent needs no keys to move between agents"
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
            Some("Done by qwen3-coder")
        );
        assert!(
            window
                .find(pane("two"))
                .label()
                .is_some_and(|name| name.starts_with("Agent 2, qwen3-coder, Write the tests")),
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
            Some("Open this agent to use that command.")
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
            "the Agents page stays in front"
        );
    });
    let sent = desk.drain();
    assert!(
        sent.contains(&Command::Code(CodeCommand::SetEngine {
            session_id: "three".into(),
            engine: Some("codex".into()),
        })),
        "agent three, not the open agent one, gets the helper: {sent:?}"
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
        "git push origin agent/tidy {}",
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
            "the agent can be watched at work: its text has {:?} of a page {:?} tall",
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
            // Enter first accepts the suggestion; the next one runs it. Run from
            // inside the shell, as chat runs it.
            shell.submit_composer(window, cx);
            if shell.workspace().active_tab == NavTab::Chat {
                shell.submit_composer(window, cx);
            }
        });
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
            "{shortcut} shows the Agents page"
        );
        assert!(
            window.try_find(pane("one")).is_some(),
            "{shortcut} shows the agents in their panes"
        );
    });
}

#[gpui_kit::test]
fn the_agents_page_opens_by_its_shortcut_and_from_its_skills_card(cx: &mut TestAppContext) {
    for shortcut in ["/coding-agents", "/all-agents", "/my-agents"] {
        by_shortcut(shortcut, cx);
    }
    let skill = sovra_core::skills::builtin_skills()
        .into_iter()
        .find(|skill| skill.name == "coding-agents")
        .expect("the skill is in the catalogue");
    let (desk, shell) = desk_and_shell(cx, SIZES[2], &five_agents());
    desk.draw(cx, |window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
        window.render_frame(cx);
        window.click("skill-search", cx);
        window.input("side by side", cx);
        window.render_frame(cx);
        let index = super::skills_example::card_index(window, &skill);
        // Try in chat.
        window.click(("skill-use", index), cx);
        window.render_frame(cx);
        shell.update(cx, |shell, cx| {
            for _ in 0..2 {
                if shell.workspace().active_tab == NavTab::Chat {
                    shell.submit_composer(window, cx);
                }
            }
        });
        for _ in 0..3 {
            window.render_frame(cx);
        }
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Code);
        assert!(window.try_find("code-agents-title").is_some());
        assert!(window.try_find(pane("three")).is_some());
    });
}
