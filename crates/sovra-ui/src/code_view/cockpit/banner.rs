//! The lines between the card and the conversation: the answer that is held
//! and can still be cancelled, the last thing done with the way back to it, why
//! something was not sent, and a request that arrived while another session is
//! in front.
//!
//! Each is one line and none of them moves the screen: the session in front
//! stays until the person presses something. They are the drawing's banner and
//! arrival line, built once as `design::status_line`: what was done is read
//! first and stands out, the rest of the sentence is quieter.

use super::*;
use gpui_kit::component::button::{Button, ButtonVariants};

/// The key that takes back a held answer and goes back to the session of the
/// last thing done. It is drawn on the button that does the same.
const BACK_KEY: &str = "Z";

/// The quiet part of a line as it stands after the strong one: with the space
/// between them, or nothing.
fn after(rest: &str) -> String {
    if rest.trim().is_empty() {
        String::new()
    } else {
        format!(" {rest}")
    }
}

/// A button of a line: the drawing's small one, so a line with buttons is as
/// tall as one without.
fn line_button(id: &'static str, label: impl Into<SharedString>, cx: &App) -> Button {
    let t = design::tokens(cx);
    design::button(id, label, cx)
        .small()
        .h(t.layout.compact_control_height)
        .min_h(t.layout.compact_control_height)
        .px(t.cockpit.inset)
}

impl CodeView {
    /// The held answer and the request that arrived, each in its two weights.
    /// `None` where the line does not stand.
    fn banner_parts(&self, cx: &App) -> (Option<rules::Line>, Option<rules::Line>) {
        let Some(shell) = self.shell.upgrade() else {
            return (None, None);
        };
        let cards = here(&shell.read(cx).state.code);
        let state = &self.cockpit.state;
        (
            rules::hold_parts(state, &cards, crate::notifications_view::now()),
            rules::arrival_parts(state, &cards),
        )
    }

    /// The lines that stand now, in the order they are read.
    pub(super) fn cockpit_banners(
        &self,
        shown: &Shown,
        hold_place: &ScrollHandle,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let (hold, arrival) = self.banner_parts(cx);
        // In a narrow page the buttons of a line stand under its words instead
        // of squeezing them into a column beside.
        let narrow = self.cockpit.width == design::WidthClass::Compact;
        let buttons = |buttons: Vec<AnyElement>| {
            h_flex()
                .flex_shrink_0()
                .max_w_full()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(t.space.small)
                .when(narrow, gpui_kit::Styled::w_full)
                .children(buttons)
        };
        let mut lines = Vec::new();
        if let Some(whole) = &shown.hold {
            let (lead, rest) = hold.map_or_else(
                || (whole.clone(), String::new()),
                |line| (line.lead, after(&line.rest)),
            );
            let cancel = line_button("code-cockpit-cancel", "Cancel", cx)
                .icon(IconName::Undo2)
                .accessibility_label("Cancel")
                .tooltip("Take it back. Nothing is sent. (Z)")
                .child(design::key_cap(BACK_KEY, design::KeyOn::Button, cx))
                .on_click(cx.listener(|view, _, window, cx| {
                    view.cockpit_feed(Input::Cancel, window, cx);
                }));
            // Not in the drawing, which has no way to skip the wait: it stays
            // quiet and after Cancel, so Cancel is the action that is seen.
            let now = line_button("code-cockpit-send-now", "Send now", cx)
                .ghost()
                .text_color(t.text_secondary)
                .tooltip("Send it without waiting")
                .on_click(cx.listener(|view, _, window, cx| {
                    view.cockpit_feed(Input::SendNow, window, cx);
                }));
            lines.push(
                design::status_line("code-cockpit-hold", design::LineKind::Held, lead, rest, cx)
                    // Not a live region: its seconds change, and what was
                    // decided is said once through the page's own.
                    .role(Role::Group)
                    .flex_shrink_0()
                    .when(narrow, gpui_kit::Styled::flex_wrap)
                    .track_scroll(hold_place)
                    .child(buttons(vec![
                        cancel.into_any_element(),
                        now.into_any_element(),
                    ]))
                    .into_any_element(),
            );
        } else if let Some((words, back)) = &shown.sent {
            // Not beside a held answer: Cancel there and the way back here are
            // one key, and the held answer is what it must take back.
            let mut row = Vec::new();
            if let Some(back) = back {
                row.push(
                    line_button("code-cockpit-back", back.clone(), cx)
                        .icon(IconName::Undo2)
                        .accessibility_label(back.clone())
                        .tooltip("Show that session again (Z)")
                        .child(design::key_cap(BACK_KEY, design::KeyOn::Button, cx))
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.cockpit_feed(Input::Cancel, window, cx);
                        }))
                        .into_any_element(),
                );
            }
            row.push(Self::banner_dismiss(
                "code-cockpit-dismiss-sent",
                |view| view.cockpit.state.dismiss_sent(),
                cx,
            ));
            lines.push(
                design::status_line(
                    "code-cockpit-sent",
                    design::LineKind::Done,
                    // All of it is what was done, so all of it is said strongly.
                    words.clone(),
                    "",
                    cx,
                )
                .flex_shrink_0()
                .when(narrow, gpui_kit::Styled::flex_wrap)
                .child(buttons(row))
                .into_any_element(),
            );
        }
        if let Some(words) = &shown.note {
            lines.push(
                design::status_line(
                    "code-cockpit-note",
                    design::LineKind::Problem,
                    words.clone(),
                    "",
                    cx,
                )
                .role(Role::Alert)
                .flex_shrink_0()
                .child(buttons(vec![Self::banner_dismiss(
                    "code-cockpit-dismiss-note",
                    |view| view.cockpit.state.dismiss_note(),
                    cx,
                )]))
                .into_any_element(),
            );
        }
        if let Some((whole, need)) = &shown.arrival {
            let (lead, rest) = arrival.map_or_else(
                || (whole.clone(), String::new()),
                |line| (line.lead, after(&line.rest)),
            );
            let show = line_button("code-cockpit-show-arrival", "Show it", cx)
                .tooltip("Put that session in front")
                .on_click(cx.listener(|view, _, window, cx| {
                    view.cockpit_feed(Input::ShowArrival, window, cx);
                }));
            let dismiss = design::round_fill_button(
                "code-cockpit-dismiss-arrival",
                IconName::Close,
                t.cockpit.dismiss,
                "Dismiss. It keeps waiting in line.",
                cx,
            )
            .on_click(cx.listener(|view, _, window, cx| {
                view.cockpit_feed(Input::DismissArrival, window, cx);
            }));
            // The edge and the shape are those of why it waits: amber and a
            // dot for a request, red and a triangle for a stuck one, green and
            // a tick for one that finished.
            let standing = design::Standing::of(*need, AgentState::Quiet);
            lines.push(
                design::status_line(
                    "code-cockpit-arrival",
                    design::LineKind::About(standing),
                    lead,
                    rest,
                    cx,
                )
                .flex_shrink_0()
                .when(narrow, gpui_kit::Styled::flex_wrap)
                .child(buttons(vec![
                    show.into_any_element(),
                    dismiss.into_any_element(),
                ]))
                .into_any_element(),
            );
        }
        lines
    }

    /// The round button that puts a line away.
    fn banner_dismiss(
        id: &'static str,
        put_away: fn(&mut Self),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        design::round_fill_button(id, IconName::Close, t.cockpit.dismiss, "Dismiss", cx)
            .on_click(cx.listener(move |view, _, _, cx| {
                put_away(view);
                cx.notify();
            }))
            .into_any_element()
    }
}
