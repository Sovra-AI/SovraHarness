//! Several agents on one job: they stand under the goal they share, New agent keeps
//! that goal for the next one, a card says what its agent is changing, and one
//! message is written once for the agents the person ticks. Each is done at the
//! smallest window, a wide one and at 200% text.

use super::*;
use sovra_core::code::feature::{Feature, Reach, Reached};

const GOAL: &str = "Let people sign up from their phone";

fn on_goal(session: CodeSessionSummary) -> CodeSessionSummary {
    CodeSessionSummary {
        feature: Some(Feature {
            id: "f1".into(),
            goal: GOAL.into(),
        }),
        ..session
    }
}

/// Two agents on one goal and one without.
fn three() -> [CodeSessionSummary; 3] {
    [
        on_goal(numbered(1, "one", "Fix the login page", Some("claude"))),
        numbered(2, "two", "Tidy the styles", Some("codex")),
        on_goal(numbered(3, "three", "Write the tests", None)),
    ]
}

fn label(window: &gpui_kit::Window, id: &str) -> String {
    window
        .find(gpui_kit::SharedString::from(id.to_owned()))
        .label()
        .unwrap_or_default()
        .to_string()
}

fn on_page(window: &mut gpui_kit::Window, id: &str, cx: &mut gpui_kit::App) {
    reveal(
        window,
        "code-agents",
        gpui_kit::SharedString::from(id.to_owned()),
        cx,
    );
}

fn message(window: &gpui_kit::Window) -> String {
    window
        .find_by_label("What the sessions should know")
        .value()
        .unwrap_or_default()
        .to_owned()
}

/// The panel, opened from the Agents page.
fn open_panel(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    show_all(window, cx);
    on_page(window, "code-agents-tell", cx);
    window.click("code-agents-tell", cx);
    window.render_frame(cx);
    on_page(window, "code-tell-title", cx);
}

#[gpui_kit::test]
fn agents_that_share_a_goal_stand_under_it_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let desk = desk_with(cx, at, &three());
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.draw(cx, |window, cx| {
                show_panes(window, cx);
                on_page(window, "code-agents-goal-f1", cx);
                assert_eq!(
                    label(window, "code-agents-goal-f1"),
                    format!("Goal: {GOAL}"),
                    "the goal stands over its sessions at {at:?}"
                );
                on_page(window, "code-agents-goal-none", cx);
                assert_eq!(label(window, "code-agents-goal-none"), "Other sessions");
                // Both measured in one frame: the page scrolls to show each.
                let goal = window.find("code-agents-goal-f1").bounds();
                let other = window.find("code-agents-goal-none").bounds();
                assert!(
                    goal.top() < other.top(),
                    "the goal comes before the sessions without one at {at:?}"
                );
                // The Sessions page groups them the same way.
                show_sessions(window, cx);
                reveal(window, "code-agents", "code-list-goal-f1", cx);
                assert_eq!(label(window, "code-list-goal-f1"), format!("Goal: {GOAL}"));
                reveal(window, "code-agents", "code-overview-row-three", cx);
                reveal(window, "code-agents", "code-list-goal-none", cx);
                assert_eq!(label(window, "code-list-goal-none"), "Other sessions");
                reveal(window, "code-agents", "code-overview-row-two", cx);
                let top = |id: &'static str| window.find(id).bounds().top();
                let (goal, other) = (top("code-list-goal-f1"), top("code-list-goal-none"));
                for id in ["code-overview-row-one", "code-overview-row-three"] {
                    assert!(
                        goal < top(id) && top(id) < other,
                        "the goal's sessions come under it at {at:?}"
                    );
                }
                assert!(
                    other < top("code-overview-row-two"),
                    "the others come after at {at:?}"
                );
            });
            cx.update_window(desk.window, |_, window, _| window.remove_window())
                .expect("the window is open");
            settle(cx);
        }
    }
}

#[gpui_kit::test]
fn agents_without_a_goal_get_no_heading(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[1]);
    desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        assert!(window.try_find("code-agents-goal-none").is_none());
        assert!(window.try_find(pane("one")).is_some());
        show_sessions(window, cx);
        assert!(window.try_find("code-list-goal-none").is_none());
        assert!(window.try_find("code-overview-row-one").is_some());
    });
}

#[gpui_kit::test]
fn panes_of_one_goal_never_share_a_row_with_another(cx: &mut TestAppContext) {
    let desk = desk_with(cx, SIZES[2], &three());
    desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        let one = window.find(pane("one")).bounds();
        let three = window.find(pane("three")).bounds();
        let two = window.find(pane("two")).bounds();
        assert_eq!(
            one.top(),
            three.top(),
            "the goal's sessions stand side by side"
        );
        assert!(
            two.top() >= one.bottom(),
            "the session without a goal starts a row of its own"
        );
    });
}

#[gpui_kit::test]
fn the_overall_goal_is_kept_for_the_next_agent_and_cleared_after_the_last(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        desk.draw(cx, |window, cx| {
            show_all(window, cx);
            on_page(window, "code-agents-new", cx);
            window.click("code-agents-new", cx);
            window.render_frame(cx);
            window.input("Add the sign-up form", cx);
            reveal(window, "code-new-agent", "code-new-agent-goal-hint", cx);
            assert!(
                label(window, "code-new-agent-goal-hint")
                    .contains("sessions with the same goal know about each other"),
                "the page says what a shared goal does at {at:?}"
            );
            reveal(window, "code-new-agent", "code-new-agent-goal", cx);
            window.click("code-new-agent-goal", cx);
            window.input(GOAL, cx);
            window.render_frame(cx);
            reveal(window, "code-new-agent", "code-new-agent-another", cx);
            window.click("code-new-agent-another", cx);
            window.render_frame(cx);
        });
        let goal = Some(Feature {
            id: String::new(),
            goal: GOAL.into(),
        });
        assert!(
            matches!(
                take(&desk.commands),
                CodeCommand::StartAgent(AgentStart { feature, prompt, .. })
                    if feature == goal && prompt == "Add the sign-up form"
            ),
            "the first session is started under the goal at {at:?}"
        );
        desk.deliver(
            CodeEvent::Opened(on_goal(numbered(
                3,
                "three",
                "Add the sign-up form",
                Some("claude"),
            ))),
            cx,
        );
        desk.drain();
        // The page stayed, with the goal still in its box.
        desk.draw(cx, |window, cx| {
            reveal(window, "code-new-agent", "code-new-agent-prompt", cx);
            window.click("code-new-agent-prompt", cx);
            window.input("Check it on a small screen", cx);
            window.render_frame(cx);
            reveal(window, "code-new-agent", "code-new-agent-start", cx);
            window.click("code-new-agent-start", cx);
            window.render_frame(cx);
        });
        let second = desk.drain();
        assert!(
            second.iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::StartAgent(AgentStart { feature, prompt, .. }))
                    if *feature == goal && prompt == "Check it on a small screen"
            )),
            "the next session joins the same goal at {at:?}: {second:?}"
        );
        desk.deliver(
            CodeEvent::Opened(on_goal(numbered(
                4,
                "four",
                "Check it on a small screen",
                Some("claude"),
            ))),
            cx,
        );
        desk.drain();
        // Start was the last of them: the next New agent begins without a goal, and
        // offers the one this project has.
        desk.draw(cx, |window, cx| {
            show_all(window, cx);
            on_page(window, "code-agents-new", cx);
            window.click("code-agents-new", cx);
            window.render_frame(cx);
            window.input("Write the help page", cx);
            reveal(window, "code-new-agent", "code-new-agent-start", cx);
            window.click("code-new-agent-start", cx);
            window.render_frame(cx);
        });
        let alone = desk.drain();
        assert!(
            alone.iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::StartAgent(AgentStart { feature: None, prompt, .. }))
                    if prompt == "Write the help page"
            )),
            "a session started later has no goal unless one is given at {at:?}: {alone:?}"
        );
        cx.update_window(desk.window, |_, window, _| window.remove_window())
            .expect("the window is open");
        settle(cx);
    }
}

#[gpui_kit::test]
fn a_goal_of_the_project_is_joined_with_one_press(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk_with(cx, at, &three());
        desk.draw(cx, |window, cx| {
            show_all(window, cx);
            on_page(window, "code-agents-new", cx);
            window.click("code-agents-new", cx);
            window.render_frame(cx);
            window.input("Add a thank-you page", cx);
            reveal(window, "code-new-agent", "code-new-agent-join-0", cx);
            assert_eq!(
                label(window, "code-new-agent-join-0"),
                format!("Join the goal: {GOAL}")
            );
            window.click("code-new-agent-join-0", cx);
            window.render_frame(cx);
            reveal(window, "code-new-agent", "code-new-agent-start", cx);
            window.click("code-new-agent-start", cx);
            window.render_frame(cx);
        });
        let started = desk.drain();
        assert!(
            started.iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::StartAgent(AgentStart { feature: Some(feature), .. }))
                    if feature.goal == GOAL
            )),
            "the session is started under the goal that was pressed at {at:?}: {started:?}"
        );
        cx.update_window(desk.window, |_, window, _| window.remove_window())
            .expect("the window is open");
        settle(cx);
    }
}

/// The lines above Send, in order, and nothing more.
fn warned(window: &mut gpui_kit::Window, lines: &[&str], cx: &mut gpui_kit::App) {
    for (index, line) in lines.iter().enumerate() {
        let id = gpui_kit::ElementId::from(("code-tell-warning", index));
        reveal(window, "code-agents", id.clone(), cx);
        assert_eq!(
            window.find(id).label().unwrap_or_default().to_string(),
            *line,
            "line {index}"
        );
    }
    assert!(
        window
            .try_find(gpui_kit::ElementId::from((
                "code-tell-warning",
                lines.len()
            )))
            .is_none(),
        "no more lines than {lines:?}"
    );
}

fn told(desk: &Desk) -> Option<(Vec<String>, String)> {
    desk.drain().into_iter().find_map(|command| match command {
        Command::Code(CodeCommand::TellAgents {
            session_ids,
            message,
        }) => Some((session_ids, message)),
        _ => None,
    })
}

#[gpui_kit::test]
fn one_message_goes_to_the_agents_that_are_ticked_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let desk = five(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.starts("one", cx);
            desk.starts("five", cx);
            desk.drain();
            desk.draw(cx, |window, cx| {
                open_panel(window, cx);
                // Nothing typed yet: Send says what is missing and cannot be pressed.
                on_page(window, "code-tell-reason", cx);
                assert_eq!(
                    label(window, "code-tell-reason"),
                    "Write what the sessions should know."
                );
                window.input("The address field is now called street", cx);
                window.render_frame(cx);
                // Nobody is ticked for the person: Send says who is missing.
                on_page(window, "code-tell-send", cx);
                assert_eq!(label(window, "code-tell-send"), "Send");
                on_page(window, "code-tell-reason", cx);
                assert_eq!(
                    label(window, "code-tell-reason"),
                    "Choose at least one session to send this to."
                );
                // One press ticks everyone at work.
                on_page(window, "code-tell-working", cx);
                assert_eq!(
                    label(window, "code-tell-working"),
                    "Tick every session working in this project"
                );
                window.click("code-tell-working", cx);
                window.render_frame(cx);
                on_page(window, "code-tell-working", cx);
                assert_eq!(
                    label(window, "code-tell-working"),
                    "Untick every session working in this project"
                );
                // Each row says what happens to it.
                on_page(window, "code-tell-reach-one", cx);
                // Claude takes nothing in until its whole request is over.
                assert_eq!(
                    label(window, "code-tell-reach-one"),
                    "Gets it as its next request, when it has finished what it is doing now"
                );
                on_page(window, "code-tell-reach-five", cx);
                assert_eq!(label(window, "code-tell-reach-five"), "Gets it now");
                on_page(window, "code-tell-reach-three", cx);
                assert_eq!(
                    label(window, "code-tell-reach-three"),
                    "Starts this session again"
                );
                on_page(window, "code-tell-send", cx);
                assert_eq!(label(window, "code-tell-send"), "Send to 2 sessions");
                // Nobody is started; the one that reads it late is said.
                warned(
                    window,
                    &["1 working session reads it only after it has finished what it is doing now."],
                    cx,
                );
                // A finished one is added: the line before Send says so.
                on_page(window, "code-tell-agent-three", cx);
                window.click("code-tell-agent-three", cx);
                window.render_frame(cx);
                warned(
                    window,
                    &[
                        "This starts 1 session that is not working now. That uses its AI service and may cost money.",
                        "1 working session reads it only after it has finished what it is doing now.",
                    ],
                    cx,
                );
                on_page(window, "code-tell-send", cx);
                assert_eq!(label(window, "code-tell-send"), "Send to 3 sessions");
                window.click("code-tell-send", cx);
                window.render_frame(cx);
            });
            assert_eq!(
                told(&desk),
                Some((
                    vec!["one".into(), "three".into(), "five".into()],
                    "The address field is now called street".into()
                )),
                "only the ticked sessions are written to at {at:?}"
            );
            desk.draw(cx, |window, cx| {
                on_page(window, "code-tell-sending", cx);
                // Pressing again while it is on its way sends nothing twice.
                on_page(window, "code-tell-send", cx);
                window.click("code-tell-send", cx);
            });
            assert_eq!(told(&desk), None, "one press is one message at {at:?}");
            desk.deliver(
                CodeEvent::AgentsTold {
                    message: "The address field is now called street".into(),
                    reached: vec![
                        Reached {
                            session_id: "one".into(),
                            result: Ok(Reach::AfterRequest),
                        },
                        Reached {
                            session_id: "three".into(),
                            result: Err("This session was archived. Resume it first.".into()),
                        },
                        Reached {
                            session_id: "five".into(),
                            result: Ok(Reach::Now),
                        },
                    ],
                },
                cx,
            );
            desk.draw(cx, |window, cx| {
                on_page(window, "code-tell-result", cx);
                assert_eq!(
                    label(window, "code-tell-result"),
                    "Sent to 2 sessions. Not sent to 1 session."
                );
                on_page(window, "code-tell-outcome-three", cx);
                assert_eq!(
                    label(window, "code-tell-outcome-three"),
                    "Session 3 · Tidy the styles · Grok: Not sent. This session was archived. Resume it first."
                );
                on_page(window, "code-tell-outcome-five", cx);
                assert!(label(window, "code-tell-outcome-five").ends_with(": Got it"));
                // It did not reach everyone: the words stay, and sending again goes
                // only to the one it missed.
                assert_eq!(message(window), "The address field is now called street");
                on_page(window, "code-tell-send", cx);
                assert_eq!(label(window, "code-tell-send"), "Send to 1 session");
                window.click("code-tell-send", cx);
                window.render_frame(cx);
            });
            assert_eq!(
                told(&desk).map(|(ids, _)| ids),
                Some(vec!["three".to_owned()])
            );
            desk.deliver(
                CodeEvent::AgentsTold {
                    message: "The address field is now called street".into(),
                    reached: vec![Reached {
                        session_id: "three".into(),
                        result: Ok(Reach::StartsAgain),
                    }],
                },
                cx,
            );
            desk.draw(cx, |window, cx| {
                on_page(window, "code-tell-result", cx);
                // Sending again is added to the same answer: all three have it.
                assert_eq!(label(window, "code-tell-result"), "Sent to 3 sessions.");
                assert_eq!(message(window), "", "the box is emptied once all got it");
                // A second message in the same panel goes to the same agents: the
                // old answer goes, and Send works.
                on_page(window, "code-tell-message", cx);
                window.click("code-tell-message", cx);
                window.input("And keep the old tests", cx);
                window.render_frame(cx);
                assert!(
                    window.try_find("code-tell-result").is_none(),
                    "the last answer is not about new words at {at:?}"
                );
                on_page(window, "code-tell-send", cx);
                assert_eq!(label(window, "code-tell-send"), "Send to 3 sessions");
                window.click("code-tell-send", cx);
                window.render_frame(cx);
            });
            assert_eq!(
                told(&desk),
                Some((
                    vec!["one".into(), "three".into(), "five".into()],
                    "And keep the old tests".into()
                )),
                "a follow-up goes out without ticking anyone again at {at:?}"
            );
            cx.update_window(desk.window, |_, window, _| window.remove_window())
                .expect("the window is open");
            settle(cx);
        }
    }
}

#[gpui_kit::test]
fn an_agent_that_changes_files_without_asking_is_named_beside_it_once_ticked(
    cx: &mut TestAppContext,
) {
    for at in SIZES {
        let mut agents = five_agents();
        agents[1].mode = PermissionMode::AcceptEdits;
        // Bypass counts only where the sandbox lets it run (it does not in tests).
        agents[2].mode = PermissionMode::Auto;
        agents[3].mode = PermissionMode::Plan;
        let desk = desk_with(cx, at, &agents);
        desk.starts("two", cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            open_panel(window, cx);
            on_page(window, "code-tell-reach-two", cx);
            assert_eq!(
                label(window, "code-tell-reach-two"),
                "Gets it as its next request, when it has finished what it is doing now"
            );
            assert!(
                window.try_find("code-tell-free-two").is_none(),
                "nothing is said beside a session that is not ticked at {at:?}"
            );
            for id in ["two", "three", "four"] {
                on_page(window, &format!("code-tell-who-{id}"), cx);
                window.click(gpui_kit::SharedString::from(format!("code-tell-who-{id}")), cx);
                window.render_frame(cx);
            }
            on_page(window, "code-tell-send", cx);
            assert_eq!(label(window, "code-tell-send"), "Send to 3 sessions", "{at:?}");
            for id in ["two", "three"] {
                on_page(window, &format!("code-tell-free-{id}"), cx);
                assert_eq!(
                    label(window, &format!("code-tell-free-{id}")),
                    "May change files without asking you first.",
                    "{id} at {at:?}"
                );
            }
            // Planning, or asking before each change, is not warned about.
            assert!(window.try_find("code-tell-free-four").is_none());
            warned(
                window,
                &[
                    "This starts 2 sessions that are not working now. That uses their AI service and may cost money.",
                    "1 working session reads it only after it has finished what it is doing now.",
                ],
                cx,
            );
        });
        cx.update_window(desk.window, |_, window, _| window.remove_window())
            .expect("the window is open");
        settle(cx);
    }
}

#[gpui_kit::test]
fn a_command_is_not_sent_to_several_agents_and_says_why(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[0]);
    desk.draw(cx, |window, cx| {
        open_panel(window, cx);
        window.input("/compact", cx);
        window.render_frame(cx);
        on_page(window, "code-tell-who-two", cx);
        window.click("code-tell-who-two", cx);
        window.render_frame(cx);
        on_page(window, "code-tell-reason", cx);
        assert_eq!(
            label(window, "code-tell-reason"),
            "Write plain words here. Words starting with / or ! are commands for one session. Type them in that session's own box."
        );
        on_page(window, "code-tell-send", cx);
        assert_eq!(label(window, "code-tell-send"), "Send to 1 session");
        window.click("code-tell-send", cx);
        window.render_frame(cx);
    });
    assert_eq!(told(&desk), None, "a command goes to nobody");
}

#[gpui_kit::test]
fn each_agents_own_half_typed_message_is_left_alone(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[2]);
    desk.draw(cx, show_panes);
    desk.draw(cx, |window, cx| {
        window.click("code-agent-draft-two", cx);
        window.input("Also check the", cx);
    });
    desk.drain();
    desk.draw(cx, |window, cx| {
        // The shortcut works from inside an agent's own box too.
        window.press(&chord("shift-b"), cx);
        window.render_frame(cx);
        on_page(window, "code-tell-title", cx);
        window.input("Use the new colours", cx);
        window.render_frame(cx);
        on_page(window, "code-tell-who-two", cx);
        window.click("code-tell-who-two", cx);
        window.render_frame(cx);
        on_page(window, "code-tell-send", cx);
        window.click("code-tell-send", cx);
        window.render_frame(cx);
    });
    let sent = desk.drain();
    assert!(
        sent.iter().any(|command| matches!(
            command,
            Command::Code(CodeCommand::TellAgents { session_ids, .. }) if session_ids == &["two".to_owned()]
        )),
        "{sent:?}"
    );
    assert!(
        !sent.iter().any(|command| matches!(
            command,
            Command::Code(CodeCommand::SaveDraft { session_id, .. }) if session_id == "two"
        )),
        "its own box is not emptied or saved over: {sent:?}"
    );
    desk.deliver(all_got("Use the new colours", &["two"]), cx);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find_by_label("Message for Write the tests").value(),
            Some("Also check the"),
            "what the person had typed for that session is still there"
        );
    });
}

#[gpui_kit::test]
fn closing_keeps_the_words_and_the_keyboard_alone_is_enough(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[1]);
    desk.starts("one", cx);
    desk.drain();
    desk.draw(cx, |window, cx| {
        open_panel(window, cx);
        window.input("Use the new colours", cx);
        window.render_frame(cx);
        // Esc closes it without sending.
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("code-tell").is_none(),
            "Esc closes the panel"
        );
    });
    assert_eq!(told(&desk), None, "closing sends nothing");
    desk.draw(cx, |window, cx| {
        // The keyboard shortcut opens it again.
        window.press(&chord("shift-b"), cx);
        window.render_frame(cx);
        on_page(window, "code-tell-title", cx);
        assert_eq!(
            message(window),
            "Use the new colours",
            "what was typed is still there"
        );
        // Tab reaches the first tick box, after the press that ticks everyone at
        // work, and Space changes it.
        window.press("tab", cx);
        window.render_frame(cx);
        assert!(
            window.find("code-tell-working").focused() == Some(true),
            "Tab goes from the words to Everyone working in this project"
        );
        window.press("tab", cx);
        window.render_frame(cx);
        assert!(
            window.find("code-tell-agent-one").focused() == Some(true),
            "and then to the first session"
        );
        on_page(window, "code-tell-send", cx);
        assert_eq!(label(window, "code-tell-send"), "Send");
        window.press("space", cx);
        window.render_frame(cx);
        assert_eq!(
            label(window, "code-tell-send"),
            "Send to 1 session",
            "Space ticks the box that has the keyboard"
        );
        window.press("space", cx);
        window.render_frame(cx);
        assert_eq!(label(window, "code-tell-send"), "Send");
        window.press("space", cx);
        window.render_frame(cx);
        assert_eq!(label(window, "code-tell-send"), "Send to 1 session");
        // Tab goes on to Send, and Enter presses it: no mouse is needed.
        for _ in 0..24 {
            if window.find("code-tell-send").focused() == Some(true) {
                break;
            }
            window.press("tab", cx);
            window.render_frame(cx);
        }
        assert!(
            window.find("code-tell-send").focused() == Some(true),
            "Tab reaches Send"
        );
        window.press("enter", cx);
        window.render_frame(cx);
    });
    assert_eq!(
        told(&desk),
        Some((vec!["one".into()], "Use the new colours".into())),
        "the keyboard alone sends the message"
    );
    desk.draw(cx, |window, cx| {
        // Cancel closes too.
        on_page(window, "code-tell-cancel", cx);
        window.click("code-tell-cancel", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-tell").is_none());
    });
    assert_eq!(told(&desk), None);
}

/// Sovra's answer that everyone got `words`.
fn all_got(words: &str, ids: &[&str]) -> CodeEvent {
    CodeEvent::AgentsTold {
        message: words.into(),
        reached: ids
            .iter()
            .map(|id| Reached {
                session_id: (*id).into(),
                result: Ok(Reach::Now),
            })
            .collect(),
    }
}

#[gpui_kit::test]
fn the_answer_is_shown_even_when_something_else_went_wrong_meanwhile(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[1]);
    desk.starts("five", cx);
    desk.drain();
    desk.draw(cx, |window, cx| {
        open_panel(window, cx);
        window.input("Use the new colours", cx);
        window.render_frame(cx);
        on_page(window, "code-tell-who-five", cx);
        window.click("code-tell-who-five", cx);
        window.render_frame(cx);
        on_page(window, "code-tell-send", cx);
        window.click("code-tell-send", cx);
        window.render_frame(cx);
    });
    assert!(told(&desk).is_some());
    // Something unrelated fails before Sovra says who got the message.
    desk.deliver(
        CodeEvent::Error("Another session's message could not be sent.".into()),
        cx,
    );
    desk.deliver(all_got("Use the new colours", &["five"]), cx);
    desk.draw(cx, |window, cx| {
        on_page(window, "code-tell-result", cx);
        assert_eq!(label(window, "code-tell-result"), "Sent to 1 session.");
        assert_eq!(
            message(window),
            "",
            "words that went out do not stay in the box to be sent twice"
        );
    });
    // An answer about other words is nobody's answer here.
    desk.deliver(all_got("Something else", &["five"]), cx);
    desk.draw(cx, |window, cx| {
        on_page(window, "code-tell-result", cx);
        assert_eq!(label(window, "code-tell-result"), "Sent to 1 session.");
    });
}

#[gpui_kit::test]
fn an_answer_that_came_while_the_panel_was_closed_is_shown_when_it_opens(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[1]);
    desk.starts("five", cx);
    desk.drain();
    desk.draw(cx, |window, cx| {
        open_panel(window, cx);
        window.input("Use the new colours", cx);
        window.render_frame(cx);
        on_page(window, "code-tell-who-five", cx);
        window.click("code-tell-who-five", cx);
        window.render_frame(cx);
        on_page(window, "code-tell-send", cx);
        window.click("code-tell-send", cx);
        window.render_frame(cx);
        // Closed before Sovra answered.
        on_page(window, "code-tell-cancel", cx);
        window.click("code-tell-cancel", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-tell").is_none());
    });
    assert!(told(&desk).is_some());
    desk.deliver(all_got("Use the new colours", &["five"]), cx);
    desk.draw(cx, |window, cx| {
        on_page(window, "code-agents-tell", cx);
        window.click("code-agents-tell", cx);
        window.render_frame(cx);
        window.render_frame(cx);
        on_page(window, "code-tell-result", cx);
        assert_eq!(label(window, "code-tell-result"), "Sent to 1 session.");
        assert_eq!(
            message(window),
            "",
            "the words went out and are not offered again"
        );
    });
    assert_eq!(told(&desk), None);
}

#[gpui_kit::test]
fn the_panel_lists_agents_under_their_goals_and_ticks_a_goal_in_one_press(cx: &mut TestAppContext) {
    for at in SIZES {
        // Agent 1 (open, on the goal) and agent 2 (no goal) are working; agent 3
        // is on the goal and has finished.
        let desk = desk_with(cx, at, &three());
        desk.starts("one", cx);
        desk.starts("two", cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            open_panel(window, cx);
            window.input("Use the new colours", cx);
            window.render_frame(cx);
            on_page(window, "code-tell-goal-f1", cx);
            assert_eq!(label(window, "code-tell-goal-f1"), format!("Goal: {GOAL}"));
            on_page(window, "code-tell-goal-none", cx);
            assert_eq!(label(window, "code-tell-goal-none"), "Other sessions");
            // Nobody is ticked for the person, whichever agent they look at.
            on_page(window, "code-tell-send", cx);
            assert_eq!(
                label(window, "code-tell-send"),
                "Send",
                "nobody is ticked at {at:?}"
            );
            // Only a goal has "Everyone on this goal".
            assert!(window.try_find("code-tell-goal-all-none").is_none());
            on_page(window, "code-tell-goal-all-f1", cx);
            assert_eq!(
                label(window, "code-tell-goal-all-f1"),
                format!("Tick every session on the goal {GOAL}")
            );
            window.click("code-tell-goal-all-f1", cx);
            window.render_frame(cx);
            on_page(window, "code-tell-goal-all-f1", cx);
            assert_eq!(
                label(window, "code-tell-goal-all-f1"),
                format!("Untick every session on the goal {GOAL}")
            );
            on_page(window, "code-tell-send", cx);
            assert_eq!(label(window, "code-tell-send"), "Send to 2 sessions");
            window.click("code-tell-send", cx);
            window.render_frame(cx);
        });
        assert_eq!(
            told(&desk).map(|(ids, _)| ids),
            Some(vec!["one".to_owned(), "three".to_owned()]),
            "the goal's sessions get it and nobody else at {at:?}"
        );
        cx.update_window(desk.window, |_, window, _| window.remove_window())
            .expect("the window is open");
        settle(cx);
    }
}

#[gpui_kit::test]
fn an_agent_that_needs_you_stays_on_top_of_the_list_above_every_goal(cx: &mut TestAppContext) {
    let desk = desk_with(cx, SIZES[1], &three());
    // Agent 3, on the goal, waits for an answer; agent 2, on no goal, works.
    desk.starts("three", cx);
    desk.asks("three", step("c1", "Run the tests: cargo test"), cx);
    desk.starts("two", cx);
    desk.drain();
    desk.draw(cx, |window, cx| {
        show_sessions(window, cx);
        reveal(window, "code-agents", "code-overview-row-three", cx);
        assert!(label(window, "code-overview-row-three").contains("Needs you"));
        let top = |window: &gpui_kit::Window, id: &'static str| {
            window
                .try_find(id)
                .unwrap_or_else(|| panic!("{id} is in the list"))
                .bounds()
                .top()
        };
        let tops = [
            "code-overview-row-three",
            "code-list-goal-f1",
            "code-overview-row-one",
            "code-list-goal-none",
            "code-overview-row-two",
        ]
        .map(|id| top(window, id));
        assert!(
            tops.is_sorted(),
            "who needs you first, then the goals, then the others: {tops:?}"
        );
    });
}

#[gpui_kit::test]
fn the_shortcut_opens_the_same_list_and_sends_nothing_by_itself(cx: &mut TestAppContext) {
    // Typed in Code's own box.
    let desk = desk(cx, SIZES[1]);
    desk.draw(cx, |window, cx| {
        type_and_send(window, "/tell-agents Use the new colours", cx);
    });
    let sent = desk.drain();
    assert!(
        !sent.iter().any(|command| matches!(
            command,
            Command::Code(
                CodeCommand::Send { .. }
                    | CodeCommand::Queue { .. }
                    | CodeCommand::RunSlash { .. }
                    | CodeCommand::TellAgents { .. }
            )
        )),
        "the shortcut sends nothing by itself: {sent:?}"
    );
    desk.draw(cx, |window, cx| {
        for _ in 0..3 {
            window.render_frame(cx);
        }
        assert!(window.try_find("code-agents-title").is_some());
        on_page(window, "code-tell-title", cx);
        assert_eq!(message(window), "Use the new colours");
        // Nobody is at work, so nobody is ticked: Send waits for a choice.
        on_page(window, "code-tell-reason", cx);
        assert_eq!(
            label(window, "code-tell-reason"),
            "Choose at least one session to send this to."
        );
        on_page(window, "code-tell-who-two", cx);
        window.click("code-tell-who-two", cx);
        window.render_frame(cx);
        on_page(window, "code-tell-send", cx);
        window.click("code-tell-send", cx);
    });
    assert_eq!(
        told(&desk),
        Some((vec!["two".into()], "Use the new colours".into()))
    );
    // From chat, by its name and by its other names.
    for shortcut in [
        "/tell-sessions Use the new colours",
        "/tell-agents Use the new colours",
        "/message-agents Use the new colours",
        "/tell-all-agents Use the new colours",
    ] {
        let (desk, shell) = desk_and_shell(cx, SIZES[1], &five_agents());
        desk.draw(cx, |window, cx| {
            shell.update(cx, |shell, cx| {
                shell.select_tab(NavTab::Chat, cx);
                shell.fill_composer_draft(shortcut, window, cx);
                shell.submit_composer(window, cx);
                if shell.workspace().active_tab == NavTab::Chat {
                    shell.submit_composer(window, cx);
                }
            });
            for _ in 0..3 {
                window.render_frame(cx);
            }
            assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Code);
            assert!(
                window.try_find("code-tell-title").is_some(),
                "{shortcut} opens the list of who gets it"
            );
            assert_eq!(message(window), "Use the new colours", "{shortcut}");
        });
        assert_eq!(told(&desk), None, "{shortcut} sends nothing by itself");
    }
}

#[gpui_kit::test]
fn the_skills_card_opens_the_same_list(cx: &mut TestAppContext) {
    let skill = sovra_core::skills::builtin_skills()
        .into_iter()
        .find(|skill| skill.name == "tell-sessions")
        .expect("the skill is in the catalogue");
    let (desk, shell) = desk_and_shell(cx, SIZES[2], &five_agents());
    desk.draw(cx, |window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
        window.render_frame(cx);
        window.click("skill-search", cx);
        window.input("several coding", cx);
        window.render_frame(cx);
        let index = super::super::skills_example::card_index(window, &skill);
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
        assert!(window.try_find("code-tell-title").is_some());
        assert!(window.try_find("code-tell-agent-three").is_some());
    });
    assert_eq!(told(&desk), None, "the card sends nothing by itself");
}

#[gpui_kit::test]
fn a_card_says_what_its_agent_is_changing_and_who_else_has_that_file(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        desk.starts("one", cx);
        desk.starts("two", cx);
        // Agent 2 changed the file; agent 1 now asks to change it too.
        desk.asks(
            "two",
            CodeCall {
                state: CallState::Done,
                ..change_step("c2")
            },
            cx,
        );
        desk.asks("one", change_step("c1"), cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            show_panes(window, cx);
            // In the narrowest window the pane attended to is the one drawn whole.
            let id = if window.try_find(pane("two")).is_some() {
                "two"
            } else {
                "one"
            };
            let (other, title, helper) = if id == "two" {
                (1, "Fix the login page", "Claude")
            } else {
                (2, "Write the tests", "Codex")
            };
            on_page(window, &format!("code-agent-changing-{id}"), cx);
            assert_eq!(
                label(window, &format!("code-agent-changing-{id}")),
                "Changing now: test_shop.py",
                "{at:?}"
            );
            on_page(window, &format!("code-agent-clash-{id}"), cx);
            assert_eq!(
                label(window, &format!("code-agent-clash-{id}")),
                format!(
                    "Session {other} “{title}” ({helper}) is changing test_shop.py right now, in this same folder."
                ),
                "{at:?}"
            );
        });
        // Its turn ended: it holds the file no longer, and the card says no more.
        desk.deliver(
            CodeEvent::TurnEnded {
                session_id: "two".into(),
                error: None,
                undoable: false,
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            show_panes(window, cx);
            assert!(
                window.try_find("code-agent-changing-two").is_none(),
                "nothing is being changed once the turn ended at {at:?}"
            );
        });
        cx.update_window(desk.window, |_, window, _| window.remove_window())
            .expect("the window is open");
        settle(cx);
    }
}

/// The words are written in the drawing's pill, whose chip says who gets them;
/// **Send** stays the last step, under the sessions and what is said of them.
#[gpui_kit::test]
fn the_box_is_the_pill_that_says_who_gets_the_words_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let desk = five(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.draw(cx, |window, cx| {
                open_panel(window, cx);
                on_page(window, "code-tell-to", cx);
                assert_eq!(
                    label(window, "code-tell-to"),
                    "No sessions chosen yet",
                    "at {at:?}"
                );
                on_page(window, "code-tell-agent-one", cx);
                window.click("code-tell-agent-one", cx);
                window.render_frame(cx);
                assert_eq!(
                    label(window, "code-tell-to"),
                    "To #1 Fix the login page",
                    "one session is said by its name at {at:?}"
                );
                on_page(window, "code-tell-agent-two", cx);
                window.click("code-tell-agent-two", cx);
                window.render_frame(cx);
                assert_eq!(
                    label(window, "code-tell-to"),
                    "To 2 sessions",
                    "the count is read beside the words at {at:?}"
                );
                let rem = window.rem_size();
                let panel = window.find("code-tell").bounds();
                let pill = window.find("code-tell-box").bounds();
                let chip = window.find("code-tell-to").bounds();
                let field = window.find("code-tell-message").bounds();
                let send = window.find("code-tell-send").bounds();
                let last = window.find("code-tell-agent-five").bounds();
                assert!(
                    panel.size.width <= rem * 53.75 + px(1.),
                    "the panel is no wider than the 860 column at {at:?}: {panel:?}"
                );
                assert!(
                    pill.left() >= panel.left() && pill.right() <= panel.right() + px(1.),
                    "the pill is in the panel at {at:?}: {pill:?} in {panel:?}"
                );
                for (name, part) in [("chip", chip), ("field", field)] {
                    assert!(
                        part.left() >= pill.left() - px(1.)
                            && part.right() <= pill.right() + px(1.)
                            && part.top() >= pill.top() - px(1.)
                            && part.bottom() <= pill.bottom() + px(1.),
                        "the {name} is inside the pill at {at:?}: {part:?} in {pill:?}"
                    );
                }
                assert!(
                    field.size.width >= rem * 5.,
                    "there is room to type at {at:?}: {field:?}"
                );
                assert!(
                    send.top() >= last.bottom() - px(1.),
                    "Send comes after the list of sessions at {at:?}: {send:?} vs {last:?}"
                );
                assert!(
                    send.left() >= panel.left()
                        && send.right() <= panel.right() + px(1.)
                        && send.bottom() <= panel.bottom() + px(1.),
                    "Send is inside the panel at {at:?}: {send:?} in {panel:?}"
                );
            });
            cx.update_window(desk.window, |_, window, _| window.remove_window())
                .expect("the window is open");
            settle(cx);
        }
    }
}
