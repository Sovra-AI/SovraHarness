//! The questions before Sovra leaves or lets go of its window.
//!
//! One dialog, whose words come from what is running at that moment, so it stays true
//! while agents finish behind it. Nothing here is remembered except that the person has
//! once chosen to keep things working ([`window_host::keep_working`]).

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::dialog::{Dialog, DialogEntrance};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, KeyBinding, KeyDownEvent, NoAction,
    ParentElement as _, Role, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div,
};
use sovra_core::Command;
use sovra_core::updates::UpdateCommand;

use crate::design::{self, SovraStyled as _, TextRole};
use crate::window_host::{self, AppWindow};
use crate::{RuntimeClient, remote_control_view::is_remote_input};

const BUTTONS: &str = "LeavingButtons";

pub(crate) fn init(cx: &mut App) {
    // A dialog takes Enter for its own answer, whichever button has the keyboard. On
    // these buttons Enter must do what the focused one says.
    cx.bind_keys([KeyBinding::new("enter", NoAction, Some(BUTTONS))]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Question {
    /// The window was closed for the first time while something runs.
    Close,
    Quit,
    Update,
    /// Not a question: Sovra is saving and about to end.
    Saving,
}

fn tell_local_only(cx: &mut App) {
    cx.defer(|cx| {
        if let Some(window) = window_host::window(cx) {
            let _ = window.update(cx, |_, window, cx| {
                window.push_notification(
                    gpui_kit::component::notification::Notification::info(
                        "Change this setting directly on your computer.",
                    ),
                    cx,
                );
            });
        }
    });
}

/// Quit, from the menu, Ctrl+Q or Settings: lists what will stop and what goes
/// on later, every time.
pub(crate) fn request_quit(cx: &mut App) {
    // Ending Sovra from a phone would also end the phone's own way back.
    if is_remote_input(cx) {
        tell_local_only(cx);
        return;
    }
    // The press may come from inside the window, which is busy until it returns.
    cx.defer(|cx| {
        if window_host::residency(cx).stays() && window_host::show(cx) {
            ask(Question::Quit, cx);
        } else {
            window_host::begin_quit(cx);
        }
    });
}

/// Restart into the downloaded version, asking first when that stops work.
pub(crate) fn request_update(cx: &mut App) {
    // Installing closes this window: a phone watching it could not see it
    // come back, so the restart is left to someone at the computer.
    if is_remote_input(cx) {
        tell_local_only(cx);
        return;
    }
    cx.defer(|cx| {
        if window_host::residency(cx).will_stop().is_empty() {
            install(cx);
        } else {
            ask(Question::Update, cx);
        }
    });
}

fn install(cx: &App) {
    let _ = cx
        .global::<RuntimeClient>()
        .0
        .send(Command::Updates(UpdateCommand::Install));
}

/// Shows `question` in the window, if one is open.
pub(crate) fn ask(question: Question, cx: &mut App) {
    cx.defer(move |cx| {
        if let Some(window) = window_host::window(cx) {
            let _ = window.update(cx, |_, window, cx| ask_in(question, window, cx));
        }
    });
}

pub(crate) fn ask_in(question: Question, window: &mut Window, cx: &mut App) {
    let before = cx.global_mut::<AppWindow>().question.replace(question);
    if before.is_some() {
        window.refresh();
        return;
    }
    window.open_dialog(cx, dialog);
}

fn dialog(dialog: Dialog, window: &mut Window, cx: &mut App) -> Dialog {
    let question = cx.global::<AppWindow>().question;
    let width = design::tokens(cx)
        .layout
        .dialog_width
        .to_pixels(window.rem_size());
    let saving = question == Some(Question::Saving);
    dialog
        .w(width)
        .entrance(DialogEntrance::None)
        .close_button(false)
        .overlay_closable(false)
        .keyboard(!saving)
        // With no button focused, Enter answers only where that loses nothing.
        .on_ok(move |_, window, cx| {
            if question == Some(Question::Close) {
                keep_working(window, cx);
            }
            false
        })
        .on_cancel(move |_, _, _| !saving)
        .on_close(|_, _, cx| cx.global_mut::<AppWindow>().question = None)
        .content(move |content, window, cx| {
            // Shrinks, so that the words scroll and the buttons stay in sight.
            content
                .min_h_0()
                .children(question.map(|question| body(question, window, cx)))
        })
        .footer(buttons(question, cx))
}

fn body(question: Question, window: &mut Window, cx: &mut App) -> AnyElement {
    let scroll = window
        .use_keyed_state("leaving-scroll", cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();
    let focus = window
        .use_keyed_state("leaving-focus", cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone()
        .tab_stop(true);
    let t = design::tokens(cx);
    let ring = cx.theme().ring;
    let running = window_host::residency(cx);
    let stops = |title: &'static str| Part {
        id: "leaving-stops",
        title_id: "leaving-stops-title",
        title,
        lines: running.will_stop(),
    };
    let goes_on = |title| Part {
        id: "leaving-goes-on",
        title_id: "leaving-goes-on-title",
        title,
        lines: running.will_go_on(),
    };
    let (heading, text, parts) = match question {
        Question::Saving => (
            "Saving your work…",
            "Sovra closes by itself when everything is saved. This can take a moment.".to_owned(),
            Vec::new(),
        ),
        _ if !running.stays() => (
            "Everything has finished",
            "Nothing is running now, so nothing is interrupted.".to_owned(),
            Vec::new(),
        ),
        Question::Close => {
            let (heading, text) = running.keep_question();
            (
                heading,
                text,
                vec![
                    stops("If you quit Sovra, these stop:"),
                    goes_on("If you quit Sovra, these go on when it is opened again:"),
                ],
            )
        }
        Question::Quit => (
            "Quit Sovra?",
            "Sovra saves first. To let the work carry on, close the window instead: opening \
             Sovra shows it again."
                .to_owned(),
            vec![stops("These will stop:"), goes_on(GO_ON)],
        ),
        Question::Update => (
            "Stop these and update?",
            "Sovra has to restart for the new version. It saves first.".to_owned(),
            vec![stops("These will stop:"), goes_on(GO_ON)],
        ),
    };
    v_flex()
        .id("leaving-body")
        .test_support()
        .role(if question == Question::Saving {
            Role::Status
        } else {
            Role::Group
        })
        .aria_label(heading)
        .w_full()
        .min_h_0()
        .gap(t.space.small)
        .p(t.space.compact)
        .rounded(t.radius.button)
        .border_1()
        .border_color(cx.theme().transparent)
        .focus(|style| style.border_color(ring))
        .track_focus(&focus)
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            let line = t.space.medium.to_pixels(window.rem_size());
            if !event.keystroke.modifiers.modified()
                && design::scroll_by_key(&event.keystroke.key, line, &scroll)
            {
                window.refresh();
                cx.stop_propagation();
            }
        })
        .child(
            div()
                .id("leaving-heading")
                .test_support()
                .role(Role::Heading)
                .aria_label(heading)
                .sovra_text(TextRole::SectionTitle, cx)
                .child(heading),
        )
        .child(
            div()
                .id("leaving-text")
                .test_support()
                .aria_label(text.clone())
                .sovra_text(TextRole::Body, cx)
                .child(text),
        )
        .children(
            parts
                .into_iter()
                .filter(|part| !part.lines.is_empty())
                .map(|part| part.draw(cx)),
        )
        .into_any_element()
}

/// Over what quitting only interrupts, once quitting is what is asked.
const GO_ON: &str = "These go on when Sovra is opened again:";

/// What quitting does to one half of what is running.
struct Part {
    id: &'static str,
    title_id: &'static str,
    title: &'static str,
    lines: Vec<String>,
}

impl Part {
    fn draw(self, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .child(
                div()
                    .id(self.title_id)
                    .test_support()
                    .aria_label(self.title)
                    .sovra_text(TextRole::Body, cx)
                    .child(self.title),
            )
            .children(self.lines.into_iter().enumerate().map(|(index, line)| {
                div()
                    .id((self.id, index))
                    .test_support()
                    .role(Role::ListItem)
                    .aria_label(line.clone())
                    .sovra_text(TextRole::Body, cx)
                    .child(format!("• {line}"))
            }))
            .into_any_element()
    }
}

fn buttons(question: Option<Question>, cx: &App) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let running = window_host::residency(cx);
    let keep = |closing: bool| {
        let id = "leaving-keep-working";
        let button = if closing {
            design::primary_button(id, "Keep working", cx)
        } else {
            // The person asked to quit, not to close: say what it does to the window.
            design::button(id, "Close window", cx).outline()
        };
        button.on_click(|_, window, cx| keep_working(window, cx))
    };
    // Not "Stop everything": a workflow only rests until Sovra is opened again,
    // and on the Workflows page those words stop it.
    let quit = || {
        design::button("leaving-stop", "Quit Sovra", cx)
            .danger()
            .on_click(|_, _, cx| {
                if is_remote_input(cx) {
                    tell_local_only(cx);
                    return;
                }
                cx.defer(window_host::begin_quit);
            })
    };
    let cancel = || {
        design::button("leaving-cancel", "Cancel", cx)
            .ghost()
            .on_click(|_, window, cx| dismiss(window, cx))
    };
    let row = h_flex()
        .id("leaving-buttons")
        .test_support()
        .key_context(BUTTONS)
        .w_full()
        .flex_wrap()
        .justify_end()
        .gap(t.space.small);
    match question {
        None | Some(Question::Saving) => row,
        Some(Question::Update) => row.child(cancel()).child(
            design::button("leaving-update", "Stop them and update", cx)
                .danger()
                .on_click(|_, window, cx| {
                    if is_remote_input(cx) {
                        tell_local_only(cx);
                        return;
                    }
                    dismiss(window, cx);
                    install(cx);
                }),
        ),
        Some(_) if !running.stays() => row.child(cancel()).child(quit()),
        Some(question) => row
            .child(keep(question == Question::Close))
            .child(cancel())
            .child(quit()),
    }
}

fn keep_working(window: &mut Window, cx: &mut App) {
    // A phone that shows this window would lose it.
    if is_remote_input(cx) {
        tell_local_only(cx);
        return;
    }
    window_host::keep_working(window, cx);
}

fn dismiss(window: &mut Window, cx: &mut App) {
    cx.global_mut::<AppWindow>().question = None;
    window.close_dialog(cx);
}
