//! Process-local details for the development window, retained across window reopens.
use crate::{
    Shell,
    design::{self, SovraStyled as _, TextRole},
};
use gpui_kit::component::{WindowExt as _, button::Button, dialog::DialogEntrance, h_flex, v_flex};
use gpui_kit::{
    App, Context, Global, InteractiveElement as _, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};

/// Only the launcher supplies these short, public notes. Never read the chat or
/// the assistant's command line to infer its task.
#[derive(Debug)]
pub struct DevelopmentLaunch {
    agent: Option<&'static str>,
    pid: u32,
    session: String,
    goal: String,
    test: String,
}

impl Global for DevelopmentLaunch {}

impl DevelopmentLaunch {
    pub fn new(pid: u32, agent: &str, session: &str, goal: &str, test: &str) -> Self {
        let agent = match agent.trim().to_ascii_lowercase().as_str() {
            "claude" => Some("Claude"),
            "codex" => Some("Codex"),
            "grok" => Some("Grok"),
            "agy" | "antigravity" => Some("Agy"),
            _ => None,
        };
        Self {
            agent,
            pid,
            session: summary(session, 140, ""),
            goal: summary(goal, 140, "No goal supplied."),
            test: summary(test, 140, "No test steps supplied."),
        }
    }
}

fn summary(text: &str, limit: usize, fallback: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return fallback.to_owned();
    }
    match line.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

// Share the build guard between the flexible title and the button. A release
// must keep its ordinary Settings action even if a launch is supplied by mistake.
fn launch(cx: &App) -> Option<&DevelopmentLaunch> {
    if cfg!(debug_assertions) {
        cx.try_global()
    } else {
        None
    }
}

pub(crate) fn session_name(cx: &App) -> Option<&str> {
    launch(cx)
        .map(|launch| launch.session.as_str())
        .filter(|name| !name.is_empty())
}

pub(crate) fn badge(narrow: bool, cx: &mut Context<Shell>) -> Button {
    let id = "development-mode-badge";
    let mode = if narrow {
        "Dev mode"
    } else {
        "Development mode"
    };
    if let Some(launch) = launch(cx) {
        let (label, accessible) = match launch.agent {
            Some(name) => {
                let prefix = if narrow { "Dev" } else { mode };
                (
                    format!("{prefix} · {name}"),
                    format!("Development mode is on. Opened by {name}. Show test details"),
                )
            }
            None => (
                mode.to_owned(),
                "Development mode is on. Show test details".to_owned(),
            ),
        };
        return design::title_button(id, label, cx)
            .accessibility_label(accessible)
            .on_click(cx.listener(|_, _, window, cx| show_details(window, cx)));
    }
    design::title_button(id, mode, cx)
        .accessibility_label("Development mode is on. Open Settings")
        .on_click(cx.listener(|shell, _, window, cx| shell.open_development_settings(window, cx)))
}

fn show_details(window: &mut Window, cx: &mut Context<Shell>) {
    let shell = cx.weak_entity();
    window.open_dialog(cx, move |dialog, window, cx| {
        let launch = cx.global::<DevelopmentLaunch>();
        let t = design::tokens(cx);
        let heading = launch.agent.map_or_else(
            || "Development mode".to_owned(),
            |name| format!("Opened by {name}"),
        );
        let pid = format!("Sovra process ID  {}", launch.pid);
        let shell = shell.clone();
        dialog
            .w(t.layout.dialog_width.to_pixels(window.rem_size()))
            .centered()
            .entrance(DialogEntrance::None)
            .title(
                div()
                    .id("development-agent")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(heading.clone())
                    .child(heading),
            )
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.medium)
                    .child(
                        div()
                            .id("development-pid")
                            .test_support()
                            .role(Role::Label)
                            .aria_label(pid.clone())
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(pid),
                    )
                    .children(
                        session_name(cx)
                            .map(|name| note("development-session", "Agent session", name, cx)),
                    )
                    .child(note("development-goal", "Goal", &launch.goal, cx))
                    .child(note("development-test", "What to test", &launch.test, cx)),
            )
            .footer(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .justify_end()
                    .gap(t.space.small)
                    .child(
                        design::button("development-settings", "Settings", cx).on_click(
                            move |_, window, cx| {
                                window.close_dialog(cx);
                                let _ = shell.update(cx, |shell, cx| {
                                    shell.open_development_settings(window, cx);
                                });
                            },
                        ),
                    )
                    .child(
                        design::primary_button("development-done", "Done", cx)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    });
}

fn note(
    id: &'static str,
    title: &'static str,
    text: &str,
    cx: &App,
) -> impl gpui_kit::IntoElement + use<> {
    v_flex()
        .id(id)
        .test_support()
        .role(Role::Group)
        .aria_label(format!("{title}. {text}"))
        .w_full()
        .min_w_0()
        .gap(design::tokens(cx).space.compact)
        .child(div().sovra_text(TextRole::SectionTitle, cx).child(title))
        .child(design::paragraph(text.to_owned()).sovra_text(TextRole::Body, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_unknown_details_do_not_invent_a_task_or_show_an_arbitrary_name() {
        let launch = DevelopmentLaunch::new(1, "codex\nOther text", "", " ", "");
        assert!(launch.agent.is_none());
        assert_eq!(launch.goal, "No goal supplied.");
        assert_eq!(launch.test, "No test steps supplied.");
    }

    #[test]
    fn notes_are_one_short_paragraph_and_preserve_unicode() {
        let launch = DevelopmentLaunch::new(
            1,
            "AGY",
            " Test task ",
            " Open\n the   window ",
            &"é".repeat(150),
        );
        assert_eq!(launch.agent, Some("Agy"));
        assert_eq!(launch.session, "Test task");
        assert_eq!(launch.goal, "Open the window");
        assert_eq!(launch.test, format!("{}…", "é".repeat(140)));
    }
}
