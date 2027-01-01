//! The lines between the card and the conversation: the answer that is held
//! and can still be cancelled, the last thing done with the way back to it, why
//! something was not sent, and a request that arrived while another session is
//! in front.
//!
//! Each is one line and none of them moves the screen: the session in front
//! stays until the person presses something.

use super::*;
use gpui_kit::component::button::ButtonVariants;

/// What one line is made of.
struct Line {
    id: &'static str,
    role: Role,
    icon: AnyElement,
    words: String,
    /// Held, not done: its edge is dashed until it is sent.
    held: bool,
    buttons: Vec<AnyElement>,
    /// Keeps where the line stands, for the one the page brings into view.
    place: Option<ScrollHandle>,
}

impl CodeView {
    /// The lines that stand now, in the order they are read.
    pub(super) fn cockpit_banners(
        shown: &Shown,
        hold_place: &ScrollHandle,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let mut lines = Vec::new();
        if let Some(words) = &shown.hold {
            let cancel = design::button("code-cockpit-cancel", "Cancel", cx)
                .small()
                .icon(IconName::Undo2)
                .tooltip("Take it back. Nothing is sent.")
                .on_click(cx.listener(|view, _, window, cx| {
                    view.cockpit_feed(Input::Cancel, window, cx);
                }));
            let now = design::button("code-cockpit-send-now", "Send now", cx)
                .small()
                .ghost()
                .tooltip("Send it without waiting")
                .on_click(cx.listener(|view, _, window, cx| {
                    view.cockpit_feed(Input::SendNow, window, cx);
                }));
            lines.push(Line {
                id: "code-cockpit-hold",
                // Not a live region: its seconds change, and what was decided
                // is said once through the page's own.
                role: Role::Group,
                icon: Icon::new(IconName::Clock)
                    .small()
                    .flex_shrink_0()
                    .text_color(t.text_secondary)
                    .into_any_element(),
                words: words.clone(),
                held: true,
                place: Some(hold_place.clone()),
                buttons: vec![cancel.into_any_element(), now.into_any_element()],
            });
        } else if let Some((words, back)) = &shown.sent {
            // Not beside a held answer: Cancel there and the way back here are
            // one key, and the held answer is what it must take back.
            let mut buttons = Vec::new();
            if let Some(back) = back {
                buttons.push(
                    design::button("code-cockpit-back", back.clone(), cx)
                        .small()
                        .icon(IconName::Undo2)
                        .tooltip("Show that session again")
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.cockpit_feed(Input::Cancel, window, cx);
                        }))
                        .into_any_element(),
                );
            }
            buttons.push(Self::banner_dismiss(
                "code-cockpit-dismiss-sent",
                |view| view.cockpit.state.dismiss_sent(),
                cx,
            ));
            lines.push(Line {
                id: "code-cockpit-sent",
                role: Role::Status,
                icon: Icon::new(IconName::CircleCheck)
                    .small()
                    .flex_shrink_0()
                    .text_color(cx.theme().success)
                    .into_any_element(),
                words: words.clone(),
                held: false,
                place: None,
                buttons,
            });
        }
        if let Some(words) = &shown.note {
            lines.push(Line {
                id: "code-cockpit-note",
                role: Role::Alert,
                icon: Icon::new(IconName::CircleAlert)
                    .small()
                    .flex_shrink_0()
                    .text_color(cx.theme().warning)
                    .into_any_element(),
                words: words.clone(),
                held: false,
                place: None,
                buttons: vec![Self::banner_dismiss(
                    "code-cockpit-dismiss-note",
                    |view| view.cockpit.state.dismiss_note(),
                    cx,
                )],
            });
        }
        if let Some((words, need)) = &shown.arrival {
            let show = design::button("code-cockpit-show-arrival", "Show it", cx)
                .small()
                .tooltip("Put that session in front")
                .on_click(cx.listener(|view, _, window, cx| {
                    view.cockpit_feed(Input::ShowArrival, window, cx);
                }));
            let dismiss = design::button("code-cockpit-dismiss-arrival", "", cx)
                .small()
                .ghost()
                .icon(IconName::Close)
                .accessibility_label("Dismiss. It keeps waiting in line.")
                .tooltip("Dismiss. It keeps waiting in line.")
                .on_click(cx.listener(|view, _, window, cx| {
                    view.cockpit_feed(Input::DismissArrival, window, cx);
                }));
            lines.push(Line {
                id: "code-cockpit-arrival",
                role: Role::Status,
                icon: mark(*need, AgentState::Quiet, cx),
                words: words.clone(),
                held: false,
                place: None,
                buttons: vec![show.into_any_element(), dismiss.into_any_element()],
            });
        }
        lines
            .into_iter()
            .map(|line| Self::banner_line(line, cx))
            .collect()
    }

    /// The small button that puts a line away.
    fn banner_dismiss(
        id: &'static str,
        put_away: fn(&mut Self),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        design::button(id, "", cx)
            .small()
            .ghost()
            .icon(IconName::Close)
            .accessibility_label("Dismiss")
            .tooltip("Dismiss")
            .on_click(cx.listener(move |view, _, _, cx| {
                put_away(view);
                cx.notify();
            }))
            .into_any_element()
    }

    fn banner_line(line: Line, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        h_flex()
            .id(line.id)
            .test_support()
            .role(line.role)
            .aria_label(line.words.clone())
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap_x(t.space.small)
            .gap_y(t.space.hair)
            .px(t.space.small)
            .py(t.space.compact)
            .rounded(t.radius.small)
            .border_1()
            .border_color(cx.theme().border)
            .when(line.held, gpui_kit::Styled::border_dashed)
            .when_some(line.place, |row, place| row.track_scroll(&place))
            .sovra_surface(Surface::Subtle, cx)
            .child(line.icon)
            .child(
                div()
                    // The words keep a width they can be read at: in a narrow
                    // page or at a large text size the buttons go under them
                    // instead of squeezing them into a column beside.
                    .flex_basis(t.cockpit.seat_min_width)
                    .flex_grow(1.)
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .child(line.words),
            )
            .children(line.buttons)
            .into_any_element()
    }
}
