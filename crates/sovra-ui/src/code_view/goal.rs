//! A compact, persistent goal status beside the Code composer, and the question
//! asked when an agent that has a goal is given another.

use super::*;
use sovra_core::code::goal::{GoalState, GoalStatus, Placement};

/// `/goal <words>` typed for an agent whose goal is active or paused: the words stay
/// in its box until the person says where they go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GoalChoice {
    pub(super) session_id: String,
    pub(super) objective: String,
    /// What was typed, to empty the box once the choice is made and accepted.
    pub(super) prompt: String,
}

/// What the question says, for the screen and for a screen reader.
pub(super) const GOAL_CHOICE_QUESTION: &str =
    "This session already has a goal. Add these words to it, or start them as a separate goal?";

impl CodeView {
    /// One line above the message box: the goal's state, what it is, and the one or
    /// two things to do about it. The full text and the progress open on a click.
    pub(super) fn goal_panel(
        &self,
        session: &str,
        goal: &GoalState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let (status, lead, icon) = match goal.status {
            GoalStatus::Active => ("Goal active", "Goal", IconName::Target),
            GoalStatus::Paused => ("Goal paused", "Paused", IconName::Pause),
            GoalStatus::Complete => ("Goal met", "Goal met", IconName::CircleCheck),
        };
        let expanded = self.goal_details.contains(session);
        let id = session.to_owned();
        let mut line = h_flex()
            .w_full()
            .min_w_0()
            .flex_nowrap()
            .items_center()
            .gap(t.space.compact)
            .child(
                // The words go to the goal itself; the state is the icon and the
                // first word of the line.
                design::button("code-goal-details", "", cx)
                    .small()
                    .ghost()
                    .flex_shrink_0()
                    .icon(icon)
                    .selected(expanded)
                    .accessibility_label(format!("{status}. Show goal details"))
                    .tooltip(format!(
                        "{status}. Show the whole goal and how far it has got"
                    ))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !view.goal_details.remove(&id) {
                            view.goal_details.insert(id.clone());
                        }
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("code-goal-objective")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .role(Role::Status)
                    .aria_label(format!("{status}: {}", goal.objective))
                    // One quiet line over the message box, as the drawing's
                    // line about what comes next.
                    .sovra_text(TextRole::Small, cx)
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{lead}: {}", goal.objective)),
            );
        let controls: &[(&str, &str, &str)] = match goal.status {
            GoalStatus::Active => &[
                ("pause", "Pause", "Pause goal"),
                ("clear", "Clear", "Clear goal"),
            ],
            GoalStatus::Paused => &[
                ("resume", "Resume", "Resume goal"),
                ("clear", "Clear", "Clear goal"),
            ],
            GoalStatus::Complete => &[("clear", "Clear", "Clear goal")],
        };
        for &(command, label, spoken) in controls {
            let id = session.to_owned();
            line = line.child(
                design::button(format!("code-goal-{command}"), label, cx)
                    .small()
                    .ghost()
                    .flex_shrink_0()
                    .accessibility_label(spoken)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.dispatch(
                            CodeCommand::Goal {
                                session_id: id.clone(),
                                input: command.into(),
                            },
                            cx,
                        );
                    })),
            );
        }
        let mut panel = v_flex()
            .id("code-goal-status")
            .test_support()
            .role(Role::Group)
            .aria_label(readout::GOAL)
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.compact)
            .child(line.min_h(t.cockpit.pill_height));
        if expanded {
            panel = panel.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .p(t.cockpit.inset)
                    .rounded(t.cockpit.line_radius)
                    .bg(t.subtle)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Note, cx)
                            .child(goal.objective.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Small, cx)
                            .text_color(t.text_secondary)
                            .child(format!(
                                "{} · {} of {} continuation rounds",
                                goal.reason.as_deref().unwrap_or("Working toward this goal"),
                                goal.rounds,
                                goal.max_rounds
                            )),
                    ),
            );
        }
        panel.into_any_element()
    }

    /// Sends `input` for `session_id`'s goal, or with `separate` as the goal of a
    /// new agent beside it. The box is emptied once the runtime accepts it.
    pub(super) fn send_goal(
        &mut self,
        session_id: String,
        input: String,
        separate: bool,
        prompt: String,
        cx: &mut Context<Self>,
    ) {
        let command = if separate {
            CodeCommand::SeparateGoal {
                session_id: session_id.clone(),
                objective: input.clone(),
            }
        } else {
            CodeCommand::Goal {
                session_id: session_id.clone(),
                input: input.clone(),
            }
        };
        match cx.global::<RuntimeClient>().0.send(Command::Code(command)) {
            Ok(()) => {
                self.notice = None;
                self.submitted_goals.insert(
                    session_id,
                    SubmittedGoal {
                        input,
                        prompt,
                        accepted: false,
                        separate,
                    },
                );
            }
            Err(error) => self.notice = Some(error.to_string()),
        }
        cx.notify();
    }

    /// A separate goal's new agent could not start: its words are still in the box
    /// they were typed in, and the reason is shown on every Code page, the Agents
    /// page included. Sending them again is not mistaken for a repeat.
    pub(super) fn separate_goal_failed(&mut self, message: &str) {
        let before = self.submitted_goals.len();
        self.submitted_goals
            .retain(|_, submitted| !submitted.separate || submitted.accepted);
        if self.submitted_goals.len() != before {
            self.notice = Some(message.to_owned());
        }
    }

    /// Empties an agent's box once the goal typed in it was accepted, wherever the
    /// box is shown: its conversation or its pane on the Agents page.
    pub(super) fn settle_goal_draft(
        &mut self,
        session_id: &str,
        draft: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .submitted_goals
            .get(session_id)
            .is_some_and(|submitted| submitted.accepted)
            && let Some(submitted) = self.submitted_goals.remove(session_id)
            && draft.read(cx).value().as_ref() == submitted.prompt
        {
            draft.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    /// The person's answer to [`GOAL_CHOICE_QUESTION`].
    fn place_goal(&mut self, placement: Option<Placement>, cx: &mut Context<Self>) {
        let Some(choice) = self.goal_choice.take() else {
            return;
        };
        let separate = match placement {
            // Cancel: the words stay in the box, as typed.
            None => {
                cx.notify();
                return;
            }
            Some(Placement::AddToCurrent) => false,
            Some(Placement::Separate) => true,
        };
        self.send_goal(
            choice.session_id,
            choice.objective,
            separate,
            choice.prompt,
            cx,
        );
    }

    /// Asked in place, under the box the words were typed in. `place` tells the
    /// conversation's copy (`chat`) from a pane's (`card`).
    pub(super) fn goal_choice_panel(
        &self,
        place: &str,
        session_id: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let choice = self
            .goal_choice
            .as_ref()
            .filter(|choice| choice.session_id == session_id)?;
        let t = design::tokens(cx);
        let id = |what: &str| {
            gpui_kit::SharedString::from(format!("code-{place}-goal-{what}-{session_id}"))
        };
        let words = format!("“{}”", choice.objective);
        let actions = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.compact)
            .child(
                design::primary_button(id("add"), "Add to its current goal", cx)
                    .small()
                    .accessibility_label("Add these words to its current goal")
                    .tooltip("The session goes on with its goal, now including these words")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.place_goal(Some(Placement::AddToCurrent), cx);
                    })),
            )
            .child(
                design::button(id("separate"), "Start it as a separate goal", cx)
                    .small()
                    .accessibility_label("Start these words as a separate goal")
                    .tooltip(
                        "A new session on this project works on it now, the same way; this one keeps its goal",
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.place_goal(Some(Placement::Separate), cx);
                    })),
            )
            .child(
                design::button(id("cancel"), "Cancel", cx)
                    .small()
                    .ghost()
                    .accessibility_label("Cancel and keep the words in the box")
                    .on_click(cx.listener(|view, _, _, cx| view.place_goal(None, cx))),
            );
        Some(
            v_flex()
                .id(id("choice"))
                .test_support()
                .role(Role::Group)
                .aria_label(GOAL_CHOICE_QUESTION)
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .gap(t.space.compact)
                .p(t.cockpit.inset)
                .rounded(t.cockpit.line_radius)
                .bg(t.subtle)
                .child(
                    div()
                        .id(id("question"))
                        .test_support()
                        .role(Role::Status)
                        .aria_label(format!("{GOAL_CHOICE_QUESTION} {words}"))
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Note, cx)
                        .child(GOAL_CHOICE_QUESTION),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Small, cx)
                        .text_color(t.text_secondary)
                        .child(words),
                )
                .child(actions)
                .into_any_element(),
        )
    }
}
