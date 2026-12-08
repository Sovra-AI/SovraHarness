//! A compact, persistent goal status beside the Code composer.

use super::*;
use sovra_core::code::goal::{GoalState, GoalStatus};

impl CodeView {
    pub(super) fn goal_panel(
        &self,
        session: &str,
        goal: &GoalState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let status = match goal.status {
            GoalStatus::Active => "Goal active",
            GoalStatus::Paused => "Goal paused",
            GoalStatus::Complete => "Goal met",
        };
        let expanded = self.goal_details.contains(session);
        let id = session.to_owned();
        let mut actions = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.compact)
            .child(
                design::button("code-goal-details", status, cx)
                    .small()
                    .ghost()
                    .selected(expanded)
                    .accessibility_label(format!("{status}. Show goal details"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !view.goal_details.remove(&id) {
                            view.goal_details.insert(id.clone());
                        }
                        cx.notify();
                    })),
            );
        let controls: &[(&str, &str)] = match goal.status {
            GoalStatus::Active => &[("pause", "Pause goal"), ("clear", "Clear goal")],
            GoalStatus::Paused => &[("resume", "Resume goal"), ("clear", "Clear goal")],
            GoalStatus::Complete => &[("clear", "Clear goal")],
        };
        for &(command, label) in controls {
            let id = session.to_owned();
            actions = actions.child(
                design::button(format!("code-goal-{command}"), label, cx)
                    .small()
                    .ghost()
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
            .p(t.space.small)
            .gap(t.space.compact)
            .sovra_surface(Surface::Subtle, cx)
            .child(actions)
            .child(
                div()
                    .id("code-goal-objective")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .role(Role::Status)
                    .aria_label(format!("{status}: {}", goal.objective))
                    .sovra_text(TextRole::Caption, cx)
                    .child(goal.objective.clone()),
            );
        if expanded {
            let progress = format!(
                "{} · {} of {} continuation rounds",
                goal.reason.as_deref().unwrap_or("Working toward this goal"),
                goal.rounds,
                goal.max_rounds
            );
            panel = panel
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
                        .id("code-goal-progress")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(progress.clone())
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(progress),
                );
        }
        panel.into_any_element()
    }
}
