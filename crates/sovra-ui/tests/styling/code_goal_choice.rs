//! `/goal <words>` typed for an agent that is already working toward a goal: the
//! person is asked, in place, whether the words join that goal or start a separate
//! one, at the smallest window, a wide one and at 200% text.

use super::*;
use sovra_core::code::goal::GoalState;

const AT: [(f32, f32, u16); 3] = [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)];
const TYPED: &str = "/goal The click for more love does not work";
const WORDS: &str = "The click for more love does not work";
const QUESTION: &str =
    "This session already has a goal. Add these words to it, or start them as a separate goal?";

fn goal_commands(sent: &[Command]) -> Vec<CodeCommand> {
    sent.iter()
        .filter_map(|command| match command {
            Command::Code(
                command @ (CodeCommand::Goal { .. } | CodeCommand::SeparateGoal { .. }),
            ) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

fn on_goal(desk: &Desk, id: &str, cx: &mut TestAppContext) {
    let mut goal = GoalState::new(1, "Update the guide".into()).expect("a goal");
    goal.rounds = 2;
    desk.deliver(
        CodeEvent::GoalChanged {
            session_id: id.into(),
            goal: Some(goal),
        },
        cx,
    );
}

/// Types the words in agent five's pane and presses its Send.
fn send_in_pane(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    show_panes(window, cx);
    if window.try_find("code-agent-row-five").is_some() {
        reveal(window, "code-agents", "code-agent-row-five", cx);
        window.click("code-agent-row-five", cx);
        window.render_frame(cx);
    }
    reveal(window, "code-agents", "code-agent-draft-five", cx);
    window.click("code-agent-draft-five", cx);
    window.input(TYPED, cx);
    reveal(window, "code-agents", "code-agent-send-five", cx);
    window.click("code-agent-send-five", cx);
    window.render_frame(cx);
}

fn pane_box(window: &gpui_kit::Window) -> String {
    window
        .find_by_label("Message for Update the guide")
        .value()
        .unwrap_or_default()
        .to_owned()
}

#[gpui_kit::test]
fn goal_words_in_a_pane_ask_first_and_go_where_the_person_chooses(cx: &mut TestAppContext) {
    for at in AT {
        for answer in ["add", "separate", "cancel"] {
            let desk = five(cx, at);
            on_goal(&desk, "five", cx);
            desk.drain();
            desk.draw(cx, |window, cx| {
                send_in_pane(window, cx);
                reveal(window, "code-agents", "code-card-goal-question-five", cx);
                assert_eq!(
                    window.find("code-card-goal-choice-five").label(),
                    Some(QUESTION),
                    "the question is asked in the pane at {at:?}"
                );
                assert_eq!(
                    window.find("code-card-goal-add-five").label(),
                    Some("Add these words to its current goal")
                );
                assert!(
                    window.try_find("code-agents-title").is_some(),
                    "the Sessions page stays in front at {at:?}"
                );
            });
            assert!(
                goal_commands(&desk.drain()).is_empty(),
                "nothing is sent before the person chooses at {at:?}"
            );
            let button = format!("code-card-goal-{answer}-five");
            desk.draw(cx, |window, cx| {
                reveal(
                    window,
                    "code-agents",
                    gpui_kit::SharedString::from(button.clone()),
                    cx,
                );
                window.click(gpui_kit::SharedString::from(button.clone()), cx);
                window.render_frame(cx);
                assert!(
                    window.try_find("code-card-goal-choice-five").is_none(),
                    "the question goes once it is answered at {at:?}"
                );
            });
            let sent = goal_commands(&desk.drain());
            let accepted_by = match answer {
                "add" => {
                    assert_eq!(
                        sent,
                        vec![CodeCommand::Goal {
                            session_id: "five".into(),
                            input: WORDS.into(),
                        }],
                        "{answer} at {at:?}"
                    );
                    Some("five")
                }
                "separate" => {
                    assert_eq!(
                        sent,
                        vec![CodeCommand::SeparateGoal {
                            session_id: "five".into(),
                            objective: WORDS.into(),
                        }],
                        "{answer} at {at:?}"
                    );
                    // The new agent beside it takes the goal.
                    Some("six")
                }
                _ => {
                    assert!(sent.is_empty(), "Cancel sends nothing at {at:?}: {sent:?}");
                    None
                }
            };
            if let Some(session_id) = accepted_by {
                desk.deliver(
                    CodeEvent::GoalAccepted {
                        session_id: session_id.into(),
                        input: WORDS.into(),
                    },
                    cx,
                );
            }
            desk.draw(cx, |window, cx| {
                window.render_frame(cx);
                window.render_frame(cx);
                let kept = pane_box(window);
                if accepted_by.is_some() {
                    assert_eq!(kept, "", "the box empties once taken at {at:?}");
                } else {
                    assert_eq!(kept, TYPED, "Cancel keeps the words at {at:?}");
                }
            });
        }
    }
}

#[gpui_kit::test]
fn goal_words_start_at_once_without_a_goal_or_after_it_is_met(cx: &mut TestAppContext) {
    for at in AT {
        for met in [false, true] {
            let desk = five(cx, at);
            if met {
                on_goal(&desk, "five", cx);
                let mut goal = GoalState::new(1, "Update the guide".into()).expect("a goal");
                goal.status = sovra_core::code::goal::GoalStatus::Complete;
                desk.deliver(
                    CodeEvent::GoalChanged {
                        session_id: "five".into(),
                        goal: Some(goal),
                    },
                    cx,
                );
            }
            desk.drain();
            desk.draw(cx, |window, cx| {
                send_in_pane(window, cx);
                assert!(
                    window.try_find("code-card-goal-choice-five").is_none(),
                    "nothing to ask at {at:?}, met: {met}"
                );
            });
            assert_eq!(
                goal_commands(&desk.drain()),
                vec![CodeCommand::Goal {
                    session_id: "five".into(),
                    input: WORDS.into(),
                }],
                "it starts now at {at:?}, met: {met}"
            );
        }
    }
}

#[gpui_kit::test]
fn goal_words_in_the_conversation_ask_under_its_box(cx: &mut TestAppContext) {
    for at in AT {
        let desk = desk_with(cx, at, &[numbered(5, "five", "Update the guide", None)]);
        on_goal(&desk, "five", cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            reveal(window, "code-composer", "code-draft", cx);
            window.click("code-draft", cx);
            window.input(TYPED, cx);
            window.press("enter", cx);
            window.render_frame(cx);
        });
        let early = desk.drain();
        assert!(goal_commands(&early).is_empty(), "{early:?}");
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window
                    .try_find("code-chat-goal-choice-five")
                    .and_then(|choice| choice.label().map(ToOwned::to_owned))
                    .as_deref(),
                Some(QUESTION),
                "asked under the conversation's box at {at:?}: {early:?}"
            );
            reveal(window, "code-composer", "code-chat-goal-separate-five", cx);
            window.click("code-chat-goal-separate-five", cx);
        });
        assert_eq!(
            goal_commands(&desk.drain()),
            vec![CodeCommand::SeparateGoal {
                session_id: "five".into(),
                objective: WORDS.into(),
            }],
            "at {at:?}"
        );
    }
}

#[gpui_kit::test]
fn a_separate_goal_that_cannot_start_says_why_and_keeps_the_words(cx: &mut TestAppContext) {
    const WHY: &str = "Sovra keeps as many sessions as it can hold already.";
    for at in AT {
        let desk = five(cx, at);
        on_goal(&desk, "five", cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            send_in_pane(window, cx);
            reveal(window, "code-agents", "code-card-goal-separate-five", cx);
            window.click("code-card-goal-separate-five", cx);
        });
        desk.drain();
        desk.deliver(
            CodeEvent::AgentNotStarted {
                title: WORDS.into(),
                message: WHY.into(),
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("code-error").label(),
                Some(WHY),
                "the reason shows on the Sessions page at {at:?}"
            );
            assert_eq!(pane_box(window), TYPED, "the words stay at {at:?}");
            // Sent again, the question is asked again rather than ignored.
            reveal(window, "code-agents", "code-agent-send-five", cx);
            window.click("code-agent-send-five", cx);
            window.render_frame(cx);
            assert!(
                window.try_find("code-card-goal-question-five").is_some(),
                "asked again at {at:?}"
            );
        });
    }
}
