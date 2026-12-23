//! An agent Sovra stopped in the middle of its work: the note says what may have
//! happened to each step and never that nothing did, Carry on and Leave it send the
//! person's choice, a program the dead run left is stopped only on a click, Carry on
//! all leaves alone the agents that stopped during a step, and `/carry-on` does the
//! same from chat or the Skills page.

use super::code_workspace::{deliver, reveal};
use super::knowledge_profile::settle;
use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext, px, size};
use sovra_core::{
    Command, Event, NavTab,
    code::{
        CodeCommand, CodeEvent, CodeSessionSummary, PermissionMode,
        inbox::{Delivery, QueuedMessage},
        unfinished::{EarlierProgram, History, Interrupted, Leftovers, RunId, Step, Unfinished},
    },
    models::InterfaceScale,
};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

const SIZES: [(f32, f32, u16); 4] = [
    (640., 420., 100),
    (1280., 820., 100),
    (2560., 1440., 100),
    (640., 420., 200),
];

struct Desk {
    window: AnyWindowHandle,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
    shell: gpui_kit::Entity<Shell>,
}

impl Desk {
    fn deliver(&self, event: CodeEvent, cx: &mut TestAppContext) {
        deliver(&self.events, event, cx);
    }

    /// The choices about interrupted work sent since the last look.
    fn sent(&self) -> Vec<CodeCommand> {
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .filter_map(|command| match command {
                Command::Code(
                    command @ (CodeCommand::CarryOn { .. }
                    | CodeCommand::LeaveIt { .. }
                    | CodeCommand::StopLeftovers { .. }),
                ) => Some(command),
                _ => None,
            })
            .collect()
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

    fn offer(&self, id: &str, interrupted: Interrupted, cx: &mut TestAppContext) {
        self.deliver(
            CodeEvent::Unfinished {
                session_id: id.into(),
                interrupted: Some(interrupted),
            },
            cx,
        );
    }
}

fn agent(number: u32, id: &str, title: &str) -> CodeSessionSummary {
    CodeSessionSummary {
        feature: None,
        last_active: None,
        number: Some(number),
        thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
        engine: Some("claude".into()),
        agent: None,
        id: id.into(),
        title: title.into(),
        folder: "/projects/garden".into(),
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

fn three() -> [CodeSessionSummary; 3] {
    [
        agent(1, "one", "Publish the garden site"),
        agent(2, "two", "Write the tests"),
        agent(3, "three", "Tidy the styles"),
    ]
}

/// These agents on one project, the first open, in Code.
fn desk(cx: &mut TestAppContext, (width, height, scale): (f32, f32, u16)) -> Desk {
    let sessions = three();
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
        shell: held.expect("the window made its shell"),
    };
    desk.deliver(
        CodeEvent::Loaded {
            sessions: sessions.to_vec(),
            sandboxed: false,
        },
        cx,
    );
    desk.deliver(CodeEvent::Opened(sessions[0].clone()), cx);
    desk.sent();
    desk
}

fn record(id: &str) -> Unfinished {
    Unfinished::new(
        id.into(),
        1,
        "Publish the garden site",
        None,
        History::WithEngine,
        RunId::new(&"b".repeat(64)).expect("a run id"),
    )
}

fn step(call_id: &str, summary: &str, state: &str) -> Step {
    serde_json::from_value(serde_json::json!({
        "call_id": call_id, "kind": "Command", "summary": summary, "state": state
    }))
    .expect("a step")
}

/// Stopped while pushing, with a delete waiting for the person and a message queued.
fn pushing(id: &str) -> Interrupted {
    let mut record = record(id);
    record.steps = vec![
        step("push", "Run git push", "Running"),
        step("rm", "Run rm -r build", "Asking"),
    ];
    record.queued = vec![QueuedMessage {
        id: 1,
        text: "Then tell me the address".into(),
        delivery: Delivery::Held,
    }];
    Interrupted::Known(Box::new(record))
}

fn between_steps(id: &str) -> Interrupted {
    Interrupted::Known(Box::new(record(id)))
}

fn server() -> EarlierProgram {
    EarlierProgram {
        pid: 4242,
        started: 99,
        name: "npm run dev".into(),
    }
}

#[gpui_kit::test]
fn an_interrupted_agent_says_how_each_step_stood_and_offers_carry_on_at_every_size(
    cx: &mut TestAppContext,
) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let desk = desk(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.offer("one", pushing("one"), cx);
            desk.draw(cx, |window, cx| {
                reveal(
                    window,
                    "code-workspace-scroll",
                    "code-unfinished-carry-on-open-one",
                    cx,
                );
                let line = window
                    .find("code-unfinished-line-open-one")
                    .label()
                    .expect("the line is labelled")
                    .to_owned();
                assert!(
                    line.contains("git push") && line.contains("may already have happened"),
                    "{line} at {at:?}"
                );
                assert_eq!(
                    window.find("code-unfinished-step-open-one-0").label(),
                    Some("Run git push: Sovra stopped during this step. It may or may not have finished."),
                );
                assert_eq!(
                    window.find("code-unfinished-step-open-one-1").label(),
                    Some("Run rm -r build: This step was not allowed yet, so it did not run."),
                    "a step that waited did not run"
                );
                assert!(
                    window
                        .find("code-unfinished-waiting-open-one")
                        .label()
                        .is_some_and(|words| words.contains("goes after Carry on"))
                );
                assert!(
                    window.try_find("code-unfinished-stop-open-one").is_none(),
                    "nothing is known to be left going"
                );
                for id in [
                    "code-unfinished-line-open-one",
                    "code-unfinished-step-open-one-0",
                    "code-unfinished-step-open-one-1",
                ] {
                    let label = window.find(id).label().unwrap_or_default().to_lowercase();
                    assert!(!label.contains("nothing happened"), "{label}");
                }
                window.click("code-unfinished-carry-on-open-one", cx);
            });
            assert_eq!(
                desk.sent(),
                [CodeCommand::CarryOn {
                    session_id: "one".into()
                }],
                "at {at:?} in {mode:?}"
            );
            desk.draw(cx, |window, cx| {
                reveal(
                    window,
                    "code-workspace-scroll",
                    "code-unfinished-leave-open-one",
                    cx,
                );
                window.click("code-unfinished-leave-open-one", cx);
            });
            assert_eq!(
                desk.sent(),
                [CodeCommand::LeaveIt {
                    session_id: "one".into()
                }]
            );
            // Left: the offer goes, and the conversation stays open.
            desk.deliver(
                CodeEvent::Unfinished {
                    session_id: "one".into(),
                    interrupted: None,
                },
                cx,
            );
            desk.draw(cx, |window, _| {
                assert!(window.try_find("code-unfinished-open-one").is_none());
                assert!(window.try_find("code-workspace-scroll").is_some());
            });
        }
    }
}

#[gpui_kit::test]
fn carry_on_is_reached_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[3]);
    desk.offer("one", pushing("one"), cx);
    desk.draw(cx, |window, cx| window.click("code-draft", cx));
    let mut reached = false;
    for _ in 0..80 {
        reached = desk.draw(cx, |window, _| {
            window
                .try_find("code-unfinished-carry-on-open-one")
                .is_some_and(|button| button.focused() == Some(true))
        });
        if reached {
            break;
        }
        desk.draw(cx, |window, cx| window.press("tab", cx));
    }
    assert!(reached, "Tab from the message box reaches Carry on");
    desk.sent();
    desk.draw(cx, |window, cx| window.press("enter", cx));
    assert_eq!(
        desk.sent(),
        [CodeCommand::CarryOn {
            session_id: "one".into()
        }]
    );
}

#[gpui_kit::test]
fn a_program_left_going_is_stopped_only_on_a_click_and_elsewhere_it_may_still_run(
    cx: &mut TestAppContext,
) {
    for at in [SIZES[0], SIZES[3]] {
        let desk = desk(cx, at);
        desk.offer("one", between_steps("one"), cx);
        desk.deliver(
            CodeEvent::Leftovers {
                session_id: "one".into(),
                leftovers: Leftovers::Found(vec![server()]),
            },
            cx,
        );
        assert!(desk.sent().is_empty(), "nothing is stopped by itself");
        desk.draw(cx, |window, cx| {
            reveal(
                window,
                "code-workspace-scroll",
                "code-unfinished-stop-open-one",
                cx,
            );
            assert!(
                window
                    .find("code-unfinished-leftovers-open-one")
                    .label()
                    .is_some_and(|words| words.contains("also stops the programs it started"))
            );
            // Every program a click stops is named.
            assert_eq!(
                window.find("code-unfinished-program-open-one-0").label(),
                Some("npm run dev (process 4242)")
            );
            assert!(
                window
                    .try_find("code-unfinished-stop-only-open-one")
                    .is_some()
            );
            window.click("code-unfinished-stop-open-one", cx);
        });
        assert_eq!(
            desk.sent(),
            [CodeCommand::StopLeftovers {
                session_id: "one".into(),
                programs: vec![server()],
                carry_on: true,
            }],
            "exactly the program shown"
        );
        // Stopping does not have to start the agent.
        desk.draw(cx, |window, cx| {
            reveal(
                window,
                "code-workspace-scroll",
                "code-unfinished-stop-only-open-one",
                cx,
            );
            window.click("code-unfinished-stop-only-open-one", cx);
        });
        assert_eq!(
            desk.sent(),
            [CodeCommand::StopLeftovers {
                session_id: "one".into(),
                programs: vec![server()],
                carry_on: false,
            }]
        );

        // On macOS and Windows Sovra cannot look, and says so.
        desk.deliver(
            CodeEvent::Leftovers {
                session_id: "one".into(),
                leftovers: Leftovers::CannotTell,
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            reveal(
                window,
                "code-workspace-scroll",
                "code-unfinished-carry-on-open-one",
                cx,
            );
            assert!(
                window
                    .find("code-unfinished-leftovers-open-one")
                    .label()
                    .is_some_and(|words| words.contains("could still be going"))
            );
            assert!(window.try_find("code-unfinished-stop-open-one").is_none());
        });
    }
}

/// The Agents page, from the bar or, in a narrow window, from the list.
fn show_all(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    if window.try_find("code-agents-open").is_none() {
        super::code_workspace::open_list(window, cx);
        reveal(window, "code-session-list", "code-all-agents", cx);
        window.click("code-all-agents", cx);
    } else {
        window.click("code-agents-open", cx);
    }
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

#[gpui_kit::test]
fn carry_on_all_leaves_the_agent_that_stopped_during_a_step_to_the_person(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        desk.offer("one", pushing("one"), cx);
        desk.offer("two", between_steps("two"), cx);
        desk.offer("three", between_steps("three"), cx);
        desk.draw(cx, show_all);
        desk.sent();
        desk.draw(cx, |window, cx| {
            reveal(window, "code-agents", "code-carry-on-all", cx);
            assert_eq!(
                window.find("code-carry-on-all").label(),
                Some("Carry on the 2 interrupted sessions with no unfinished step"),
            );
            assert!(
                window
                    .find("code-carry-on-all-note")
                    .label()
                    .is_some_and(|words| words.starts_with("Carries on 2 of 3."))
            );
            window.click("code-carry-on-all", cx);
        });
        assert_eq!(
            desk.sent(),
            [
                CodeCommand::CarryOn {
                    session_id: "two".into()
                },
                CodeCommand::CarryOn {
                    session_id: "three".into()
                },
            ],
            "at {at:?}"
        );
        // The pane of the one that was pushing has its own offer.
        desk.draw(cx, |window, cx| {
            reveal(
                window,
                "code-agents",
                "code-unfinished-carry-on-card-one",
                cx,
            );
            window.click("code-unfinished-carry-on-card-one", cx);
        });
        assert_eq!(
            desk.sent(),
            [CodeCommand::CarryOn {
                session_id: "one".into()
            }]
        );
    }
}

#[gpui_kit::test]
fn carry_on_all_is_not_offered_for_a_single_agent(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[1]);
    desk.offer("two", between_steps("two"), cx);
    desk.draw(cx, show_all);
    desk.draw(cx, |window, _| {
        assert!(window.try_find("code-carry-on-all").is_none());
        assert!(window.try_find("code-unfinished-card-two").is_some());
    });
}

/// Types a shortcut in chat: a bare slash command opens its local help &
/// capabilities card in Chat, and its primary action runs it.
fn type_in_chat(desk: &Desk, shortcut: &str, cx: &mut TestAppContext) {
    desk.draw(cx, |_, cx| {
        desk.shell
            .update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
    });
    desk.draw(cx, |window, cx| {
        window.click("chat-composer-input", cx);
        window.input(shortcut, cx);
    });
    desk.draw(cx, |window, cx| {
        window.press("enter", cx);
        window.render_frame(cx);
    });
    desk.draw(cx, |window, cx| {
        assert!(window.find("chat-skill-help").visible());
        reveal(window, "chat-skill-help", "help-open-action", cx);
        window.click("help-open-action", cx);
    });
}

#[gpui_kit::test]
fn the_carry_on_shortcut_says_so_when_nothing_was_interrupted(cx: &mut TestAppContext) {
    for shortcut in [
        "/carry-on",
        "/interrupted-work",
        "/pick-up-where-i-left-off",
    ] {
        let desk = desk(cx, SIZES[0]);
        type_in_chat(&desk, shortcut, cx);
        desk.draw(cx, |window, cx| {
            assert_eq!(
                desk.shell.read(cx).workspace().active_tab,
                NavTab::Chat,
                "{shortcut} stays where it was typed"
            );
            assert_eq!(
                window.find("skill-command-notice").label(),
                Some(
                    "No coding session was interrupted, so there is nothing to carry on. Every session finished, or was stopped by you."
                ),
                "{shortcut}"
            );
        });
        assert!(
            !desk
                .sent()
                .iter()
                .any(|command| matches!(command, CodeCommand::CarryOn { .. })),
            "{shortcut} carries nothing on"
        );
    }
}

#[gpui_kit::test]
fn the_carry_on_shortcut_carries_on_the_safe_ones_and_opens_the_other(cx: &mut TestAppContext) {
    for at in [SIZES[0], SIZES[3], SIZES[2]] {
        let desk = desk(cx, at);
        desk.offer("one", pushing("one"), cx);
        desk.offer("two", between_steps("two"), cx);
        type_in_chat(&desk, "/carry-on", cx);
        let sent = desk.sent();
        assert!(
            sent.contains(&CodeCommand::CarryOn {
                session_id: "two".into()
            }),
            "{sent:?}"
        );
        assert!(
            !sent.contains(&CodeCommand::CarryOn {
                session_id: "one".into()
            }),
            "the push is for the person to look at first"
        );
        // Code was opened again and loads its list; the words wait for it.
        desk.deliver(
            CodeEvent::Loaded {
                sessions: three().to_vec(),
                sandboxed: false,
            },
            cx,
        );
        desk.deliver(CodeEvent::Opened(three()[0].clone()), cx);
        desk.draw(cx, |window, cx| {
            assert_eq!(desk.shell.read(cx).workspace().active_tab, NavTab::Code);
            let info = window
                .find("code-info")
                .label()
                .unwrap_or_default()
                .to_owned();
            assert!(
                info.contains("1 session carries on.")
                    && info.contains("“Publish the garden site” needs a look before it carries on"),
                "{info}"
            );
        });
    }
}

#[gpui_kit::test]
fn the_carry_on_card_on_the_skills_page_is_the_same_action(cx: &mut TestAppContext) {
    let skill = sovra_core::skills::builtin_skills()
        .into_iter()
        .find(|skill| skill.name == "carry-on")
        .expect("the skill is in the catalogue");
    let desk = desk(cx, SIZES[2]);
    desk.offer("two", between_steps("two"), cx);
    desk.draw(cx, |window, cx| {
        desk.shell
            .update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
        window.render_frame(cx);
        window.click("skill-search", cx);
        window.input("interrupted", cx);
        window.render_frame(cx);
        let index = super::skills_example::card_index(window, &skill);
        window.click(("skill-use", index), cx);
        for _ in 0..3 {
            window.render_frame(cx);
        }
    });
    assert_eq!(
        desk.sent(),
        [CodeCommand::CarryOn {
            session_id: "two".into()
        }]
    );
    desk.draw(cx, |_, cx| {
        assert_eq!(desk.shell.read(cx).workspace().active_tab, NavTab::Code);
    });
}
