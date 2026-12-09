//! A compact, persistent goal status beside the Code composer.

use super::*;
use sovra_core::code::goal::{GoalState, GoalStatus};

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
            .flex_wrap()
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
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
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
            .gap(t.space.compact)
            .child(line);
        if expanded {
            panel = panel.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .p(t.space.small)
                    .rounded(t.radius.small)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(goal.objective.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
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
}
