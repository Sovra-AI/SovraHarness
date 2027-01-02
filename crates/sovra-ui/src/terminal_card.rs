//! A terminal command in the chat. While Sovra asks, it is a card with the
//! state's colour at its edge: what Sovra wants to run, in full, why, how risky
//! it is and the three choices (Allow once / Always allow / Don't allow). While
//! it runs, the same card with the live output and **Stop**. Once it is over it
//! folds to one line on the steps rail, "Ran … · Done in 4.2s", which opens the
//! command and its output again; a command that failed stays open. Only these
//! real buttons send decisions; nothing the model writes can press them.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, button::ButtonVariants as _, h_flex,
    shimmer::ShimmerText, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClipboardItem, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::Command;
use sovra_core::terminal::{
    CallStatus, CallView, Risk, TerminalCommand, TerminalDecision, approval_choices, quoted_rules,
};

use crate::design::{self, RoundMark, SovraStyled as _, Standing, TextRole};
use crate::{RuntimeClient, Shell};

/// Lines shown while the card is collapsed: enough to follow progress at a glance.
const COLLAPSED_LINES: usize = 8;

fn send(cx: &mut gpui_kit::App, command: TerminalCommand) {
    let _ = cx
        .global::<RuntimeClient>()
        .0
        .send(Command::Terminal(command));
}

/// `expanded` is "Show all output"; `open` is the reader's choice for a command
/// that is over (folded unless it failed).
pub(crate) fn render(
    view: &CallView,
    index: usize,
    expanded: bool,
    open: Option<bool>,
    scroll: Option<&crate::follow_end::EndScroll>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    match &view.call.status {
        CallStatus::AwaitingApproval => asking(view, index, expanded, scroll, cx),
        CallStatus::Running => running(view, index, expanded, scroll, cx),
        CallStatus::Finished { .. } | CallStatus::TimedOut { .. } => {
            over(view, index, "Ran", (expanded, open), scroll, cx)
        }
        CallStatus::Stopped { .. } => over(view, index, "Stopped", (expanded, open), scroll, cx),
        CallStatus::Declined | CallStatus::Expired | CallStatus::Disabled => {
            over(view, index, "Didn't run", (expanded, open), scroll, cx)
        }
        CallStatus::FailedToStart { .. } => {
            over(view, index, "Couldn't run", (expanded, open), scroll, cx)
        }
    }
}

/// Why Sovra runs it, in the card's quiet words.
fn why(view: &CallView, cx: &Context<Shell>) -> Option<gpui_kit::Div> {
    let description = &view.call.description;
    (!description.is_empty()).then(|| design::ask_why(description.clone(), cx))
}

/// The card's first line: what it is about in the state's ink, then how it stands.
fn top_line(
    label: &'static str,
    standing: Standing,
    index: usize,
    status: &CallStatus,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap_x(t.cockpit.gap)
        .child(design::ask_label(label, standing, cx))
        .child(status_words(index, status, cx))
}

/// The command while Sovra asks: the whole of it, and the three answers.
fn asking(
    view: &CallView,
    index: usize,
    expanded: bool,
    scroll: Option<&crate::follow_end::EndScroll>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let call = &view.call;
    let mut card = design::ask_card(("terminal-card", index), Standing::Needs, cx)
        .aria_label(format!("Sovra wants to run a command: {}", call.command))
        .child(top_line(
            "Wants to run",
            Standing::Needs,
            index,
            &call.status,
            cx,
        ))
        .children(why(view, cx))
        // The command is never cut while the person is asked about it.
        .child(terminal_pane(view, index, expanded, scroll, cx));
    if !call.prompt.risks.is_empty() {
        card = card.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(t.space.compact)
                .children(call.prompt.risks.iter().map(|risk| risk_chip(*risk, cx))),
        );
    }
    card.child(approval_actions(view, index, cx))
        .into_any_element()
}

/// The command while it runs: its output as it comes, and **Stop**.
fn running(
    view: &CallView,
    index: usize,
    expanded: bool,
    scroll: Option<&crate::follow_end::EndScroll>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let call = &view.call;
    let call_id = call.call_id.clone();
    design::ask_card(("terminal-card", index), Standing::Working, cx)
        .aria_label(format!("Running a command: {}", call.command))
        .child(top_line(
            "Running",
            Standing::Working,
            index,
            &call.status,
            cx,
        ))
        .children(why(view, cx))
        .child(terminal_pane(view, index, expanded, scroll, cx))
        .child(
            h_flex().w_full().flex_wrap().gap(t.space.small).child(
                design::stop_button(("terminal-stop", index), "Stop", cx)
                    .icon(IconName::Square)
                    .accessibility_label("Stop this command")
                    .on_click(move |_, _, cx| {
                        send(
                            cx,
                            TerminalCommand::Stop {
                                call_id: call_id.clone(),
                            },
                        );
                    })
                    .map(design::in_sight),
            ),
        )
        .into_any_element()
}

/// A command that is over, as one line of the steps rail: `word` ("Ran"), the
/// command and how it ended. A press shows the command and its output again. One
/// that failed is open, with its mark, until the reader folds it.
fn over(
    view: &CallView,
    index: usize,
    word: &'static str,
    (expanded, open): (bool, Option<bool>),
    scroll: Option<&crate::follow_end::EndScroll>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let call = &view.call;
    let failed = call.status.is_failure();
    let open = open.unwrap_or(failed);
    let ended = call.status.label();
    let does = if open {
        "Hide the command and its output"
    } else {
        "Show the command and its output"
    };
    // A tick is not drawn: only what failed has a mark, and says so in words.
    let mark = failed.then(|| {
        design::round_mark(RoundMark::Problem, t.layout.badge_size, cx).into_any_element()
    });
    let call_id = call.call_id.clone();
    let header = design::steps_header(
        ("terminal-fold", index),
        open,
        word,
        Some(format!("{} · {ended}", call.command).into()),
        mark,
        cx,
    )
    .accessibility_label(format!("{word}: {} · {ended}. {does}", call.command))
    .on_click(cx.listener(move |shell, _, _, cx| {
        shell.chat.terminal_open.insert(call_id.clone(), !open);
        // The row is as tall as what it shows.
        shell.chat.remeasure_terminal();
        shell.refresh_transcript(cx);
    }))
    .map(design::in_sight);
    let mut row = v_flex()
        .id(("terminal-card", index))
        .test_support()
        .aria_label(format!("Terminal command: {}", call.command))
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .child(header);
    if open {
        row = row
            .child(
                div()
                    .px(t.space.compact)
                    .child(status_words(index, &call.status, cx)),
            )
            .children(why(view, cx).map(|why| why.px(t.space.compact)))
            .child(terminal_pane(view, index, expanded, scroll, cx));
    }
    // Why it ran without asking is read without a press.
    if let Some(reason) = call.permission.label() {
        row = row.child(
            div()
                .id(("terminal-permission", index))
                .test_support()
                .px(t.space.compact)
                .sovra_text(TextRole::Fine, cx)
                .text_color(cx.theme().muted_foreground)
                .whitespace_normal()
                .child(reason),
        );
    }
    design::steps_rail([row], cx).into_any_element()
}

/// How the command stands, in words: quiet, in the danger colour when it
/// failed, and shimmering while it runs.
fn status_words(
    index: usize,
    status: &CallStatus,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let label = status.label();
    let colour = if status.is_failure() {
        cx.theme().danger
    } else {
        cx.theme().muted_foreground
    };
    div()
        .id(("terminal-status", index))
        .test_support()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Small, cx)
        .text_color(colour)
        .aria_label(label.clone())
        .child(if *status == CallStatus::Running {
            ShimmerText::new(label).into_any_element()
        } else {
            SharedString::from(label).into_any_element()
        })
}

/// The command as a terminal shows it, with its output underneath.
fn terminal_pane(
    view: &CallView,
    index: usize,
    expanded: bool,
    scroll: Option<&crate::follow_end::EndScroll>,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let call = &view.call;
    let mono = cx.theme().mono_font_family.clone();
    let folder = short_folder(&call.working_dir);
    let total = view.lines.len() + usize::from(!view.partial.is_empty());
    let shown: Vec<&str> = view
        .lines
        .iter()
        .map(String::as_str)
        .chain((!view.partial.is_empty()).then_some(view.partial.as_str()))
        .collect();
    let hidden_above = if expanded {
        0
    } else {
        shown.len().saturating_sub(COLLAPSED_LINES)
    };
    let output = shown[hidden_above..].join("\n");
    let omitted = view.omitted_lines + hidden_above as u64;

    // The folder gets its own line so a long path can never squeeze the command
    // itself in a narrow pane or at large text sizes.
    let command_line = v_flex()
        .w_full()
        .min_w_0()
        .child(
            div()
                .w_full()
                .min_w_0()
                .truncate()
                .text_color(t.text_secondary)
                .child(folder),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.small)
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(t.accent.violet_light)
                        .child("$"),
                )
                .child(
                    div()
                        .id(("terminal-command", index))
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_color(cx.theme().foreground)
                        .child(call.command.clone()),
                ),
        );

    let mut pane = v_flex()
        .w_full()
        .min_w_0()
        .p(t.space.small)
        .gap(t.space.compact)
        .rounded(t.chat.code_radius)
        .bg(t.code_background)
        .font_family(mono)
        .sovra_text(TextRole::Small, cx)
        .child(command_line);

    if total > 0 {
        if omitted > 0 {
            pane = pane.child(
                div()
                    .text_color(t.text_secondary)
                    .child(format!("… {omitted} earlier lines")),
            );
        }
        let body = div()
            .id(("terminal-output", index))
            .test_support()
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .text_color(cx.theme().foreground.alpha(0.85))
            .child(output);
        pane = pane.child(if expanded {
            let body = body
                .max_h(t.chat.terminal_output_max_height)
                .overflow_y_scroll();
            match scroll {
                // "Show all output" keeps showing the newest lines, as the
                // collapsed card does, unless the reader scrolled up in the box.
                Some(scroll) => scroll.attach(body, cx).into_any_element(),
                None => body.into_any_element(),
            }
        } else {
            body.into_any_element()
        });
    }

    let mut footer = h_flex().w_full().flex_wrap().gap(t.space.hair);
    if shown.len() > COLLAPSED_LINES {
        let call_id = call.call_id.clone();
        footer = footer.child(
            design::button(
                ("terminal-expand", index),
                if expanded {
                    "Show less"
                } else {
                    "Show all output"
                },
                cx,
            )
            .ghost()
            .xsmall()
            .icon(if expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .on_click(cx.listener(move |shell, _, _, cx| {
                if shell.chat.terminal_expanded.remove(&call_id) {
                    shell.chat.terminal_scroll.remove(&call_id);
                } else {
                    shell.chat.terminal_expanded.insert(call_id.clone());
                    shell
                        .chat
                        .terminal_scroll
                        .insert(call_id.clone(), crate::follow_end::EndScroll::default());
                }
                shell.chat.remeasure_terminal();
                shell.refresh_transcript(cx);
            }))
            .map(design::in_sight),
        );
    }
    let copy_command = call.command.clone();
    footer = footer.child(
        design::button(("terminal-copy-command", index), "Copy command", cx)
            .ghost()
            .xsmall()
            .icon(IconName::Copy)
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy_command.clone()));
            })
            .map(design::in_sight),
    );
    if total > 0 {
        // Joined when the button is pressed: a card keeps up to 500 long
        // lines, and a running command redraws on every new line.
        let call_id = call.call_id.clone();
        footer = footer.child(
            design::button(("terminal-copy-output", index), "Copy output", cx)
                .ghost()
                .xsmall()
                .icon(IconName::Copy)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if let Some(output) = shell
                        .state
                        .terminal
                        .calls()
                        .find(|(_, view)| view.call.call_id == call_id)
                        .map(|(_, view)| copy_text(view))
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(output));
                    }
                }))
                .map(design::in_sight),
        );
    }
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .child(pane)
        .child(footer)
}

/// Everything the card still holds of a command's output, one line per line.
fn copy_text(view: &CallView) -> String {
    joined_output(view.lines.iter().map(String::as_str), &view.partial)
}

/// `lines` and then the unfinished last line, joined with line breaks.
fn joined_output<'a>(lines: impl Iterator<Item = &'a str>, partial: &'a str) -> String {
    let mut text = String::new();
    for line in lines.chain((!partial.is_empty()).then_some(partial)) {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(line);
    }
    text
}

/// `~/projects/app` for paths under the home folder; otherwise the last two parts.
fn short_folder(path: &str) -> String {
    let parts: Vec<&str> = path
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    match parts.as_slice() {
        [] => path.to_owned(),
        // `/home/<name>` and `/Users/<name>` are the home folder.
        ["home" | "Users", _] => "~".to_owned(),
        ["home" | "Users", _, rest @ ..] if rest.len() <= 2 => format!("~/{}", rest.join("/")),
        [.., parent, last] => format!("…/{parent}/{last}"),
        [only] => (*only).to_owned(),
    }
}

fn risk_chip(risk: Risk, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let tone = if risk.is_serious() {
        cx.theme().danger
    } else {
        cx.theme().warning
    };
    h_flex()
        .items_center()
        .gap(t.space.hair)
        .px(t.space.small)
        .py(t.space.hair)
        .rounded(t.radius.pill)
        .border_1()
        .border_color(tone.alpha(0.4))
        .text_color(tone)
        .sovra_text(TextRole::Small, cx)
        .child(
            Icon::new(if risk.is_serious() {
                IconName::TriangleAlert
            } else {
                IconName::CircleAlert
            })
            .xsmall(),
        )
        .child(risk.label())
}

fn approval_actions(
    view: &CallView,
    index: usize,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let call = &view.call;
    let decide = |decision: TerminalDecision| {
        let call_id = call.call_id.clone();
        move |_: &gpui_kit::ClickEvent, _: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
            send(
                cx,
                TerminalCommand::Decide {
                    call_id: call_id.clone(),
                    decision,
                },
            );
        }
    };
    let rules = &call.prompt.suggested_rules;
    let mut buttons = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small);
    for choice in approval_choices(&call.prompt) {
        let decision = choice.decision;
        let button = match decision {
            TerminalDecision::AllowOnce => {
                design::card_button(("terminal-allow-once", index), choice.label, None, cx)
                    .primary()
                    .accessibility_label(format!("Allow this command once: {}", call.command))
            }
            // What "always" lets through stands in the button itself.
            TerminalDecision::AlwaysAllow => {
                design::card_button(("terminal-always-allow", index), choice.label, None, cx)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .sovra_text(TextRole::Fine, cx)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_color(t.text_secondary)
                            .child(quoted_rules(rules)),
                    )
                    .accessibility_label(format!(
                        "Always allow commands starting with {}",
                        quoted_rules(rules)
                    ))
            }
            TerminalDecision::Deny => {
                // It stands at the row's far end, apart from the two that allow.
                buttons = buttons.child(div().flex_1().min_w_0());
                design::danger_words_button(("terminal-deny", index), choice.label, None, cx)
                    .accessibility_label("Don't run this command")
            }
        };
        buttons = buttons.child(design::in_sight(button.on_click(decide(decision))));
    }
    let hint = if rules.is_empty() {
        "This kind of command is checked every time, so there's no “always” option.".to_owned()
    } else {
        format!(
            "“Always allow” lets commands starting with {} run without asking. You can undo it in Settings.",
            quoted_rules(rules)
        )
    };
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.cockpit.card_gap)
        .child(buttons)
        .child(design::ask_why(hint, cx))
}

#[cfg(test)]
mod tests {
    use super::{joined_output, short_folder};

    #[test]
    fn copied_output_is_every_kept_line_and_the_unfinished_one() {
        assert_eq!(
            joined_output(["one", "two"].into_iter(), "thr"),
            "one\ntwo\nthr"
        );
        assert_eq!(joined_output(["one", ""].into_iter(), ""), "one\n");
        assert_eq!(joined_output(std::iter::empty(), "only"), "only");
        assert_eq!(joined_output(std::iter::empty(), ""), "");
    }

    #[test]
    fn folders_are_shortened_for_the_card() {
        assert_eq!(short_folder("/home/ada"), "~");
        assert_eq!(short_folder("/Users/ada/code/app"), "~/code/app");
        assert_eq!(short_folder("/srv/data/projects/app"), "…/projects/app");
        assert_eq!(short_folder("C:\\Users\\ada"), "…/Users/ada");
        assert_eq!(short_folder("/"), "/");
        assert_eq!(short_folder("/tmp"), "tmp");
    }
}
