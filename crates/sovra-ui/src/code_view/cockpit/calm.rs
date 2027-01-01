//! The screen with no session in front: "Nothing needs you" with what everyone
//! is working on, or **All sessions** when the person asked for the list while
//! something waits.

use super::*;
use crate::code_view::agents::caption;
use gpui_kit::component::button::ButtonVariants;
use sovra_core::code::cockpit::{Calm, CalmKind};

/// The screen in place of a session in front.
pub(super) struct CalmShown {
    pub(super) calm: Calm,
    /// Every session of the project, in number order, with what it is for.
    pub(super) rows: Vec<(Seat, Option<String>)>,
}

/// What a row says to a screen reader: who, where, how it stands, what it is
/// for and what it is doing.
fn says(seat: &Seat, goal: Option<&str>) -> String {
    let mut words = format!("Show {} in {}. {}", seat.who, seat.place, seat.pill);
    for more in [
        goal.map(|goal| format!("Goal: {goal}")),
        Some(seat.doing.clone()),
    ]
    .into_iter()
    .flatten()
    .filter(|more| !more.trim().is_empty())
    {
        words.push_str(". ");
        words.push_str(more.trim());
    }
    words
}

impl CodeView {
    pub(super) fn cockpit_calm(shown: &CalmShown, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let calm = &shown.calm;
        let clear = calm.kind == CalmKind::AllClear;
        let colour = if clear {
            cx.theme().success
        } else {
            t.text_secondary
        };
        let round = h_flex()
            .flex_shrink_0()
            .size(t.cockpit.calm_mark)
            .items_center()
            .justify_center()
            .rounded(t.radius.pill)
            .border_2()
            .border_color(colour)
            // A tick drawn whole for all clear; a dashed edge otherwise, so the
            // two are told apart without their colour.
            .when(!clear, gpui_kit::Styled::border_dashed)
            .child(
                Icon::new(if clear {
                    IconName::Check
                } else {
                    IconName::LayoutGrid
                })
                .text_color(colour),
            );
        let head = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(t.space.medium)
            .child(round)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(t.space.hair)
                    .child(
                        div()
                            .id("code-cockpit-calm-heading")
                            .test_support()
                            .role(Role::Heading)
                            .aria_label(calm.heading)
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Title, cx)
                            .child(calm.heading),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .items_center()
                            .gap_x(t.space.small)
                            .gap_y(t.space.hair)
                            .child(
                                caption(calm.line.clone(), cx)
                                    .id("code-cockpit-calm-line")
                                    .test_support()
                                    .role(Role::Status)
                                    .aria_label(calm.line.clone())
                                    .w_auto()
                                    .max_w_full(),
                            )
                            .children((calm.kind == CalmKind::AllSessions).then(|| {
                                design::button("code-cockpit-head", "Back to what needs you", cx)
                                    .small()
                                    .tooltip("Show the session that has waited longest")
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.cockpit_feed(Input::Head, window, cx);
                                    }))
                            }))
                            // The line under this starts one from a sentence.
                            // The form with every choice (which program, how
                            // much it asks) is named here too: the title row's
                            // button is only a plus in a narrow page.
                            .children((calm.kind == CalmKind::NoSessions).then(|| {
                                design::button("code-cockpit-calm-new", "New session", cx)
                                    .small()
                                    .icon(IconName::Plus)
                                    .tooltip("Choose the program and how much it asks first")
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.show_new_agent(window, cx);
                                    }))
                            })),
                    ),
            );
        let list = (!shown.rows.is_empty()).then(|| {
            v_flex()
                .id("code-cockpit-calm-rows")
                .test_support()
                .role(Role::List)
                .aria_label("What everyone is working on")
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(t.text_secondary)
                        .child("What everyone is working on"),
                )
                .children(
                    shown
                        .rows
                        .iter()
                        .map(|(seat, goal)| Self::cockpit_calm_row(seat, goal.as_deref(), cx)),
                )
        });
        v_flex()
            .id("code-cockpit-calm")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("{}. {}", calm.heading, calm.line))
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.medium)
            .py(t.space.medium)
            .child(head)
            .children(list)
            .into_any_element()
    }

    /// One session: its ring, where it works and who it is, then what it is for
    /// and what it is doing. Pressing it puts it in front.
    fn cockpit_calm_row(seat: &Seat, goal: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let line = |text: String, role: TextRole, dim: bool, cx: &App| {
            div()
                .w_full()
                .min_w_0()
                .truncate()
                .sovra_text(role, cx)
                .when(dim, |line| line.text_color(t.text_secondary))
                .child(text)
        };
        let who = v_flex()
            .min_w_0()
            .items_start()
            // Names stand in a column where the page has room for one.
            .flex_basis(t.cockpit.seat_min_width)
            .flex_grow(1.)
            .child(line(seat.place.clone(), TextRole::Item, false, cx))
            .child(line(seat.who.clone(), TextRole::Caption, true, cx));
        let what = v_flex()
            .min_w_0()
            .items_start()
            .flex_basis(t.cockpit.seat_width)
            .flex_grow(1.)
            .children(goal.map(|goal| line(goal.to_owned(), TextRole::Caption, false, cx)))
            .child(line(seat.doing.clone(), TextRole::Caption, true, cx));
        let body = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(t.space.small)
            .child(presence::ring(
                "calm",
                seat,
                design::AvatarSize::Seat,
                Surface::Canvas,
            ))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .items_start()
                    .gap_x(t.space.medium)
                    .child(who)
                    .child(what),
            );
        let id = seat.id.clone();
        design::button(format!("code-cockpit-calm-row-{}", seat.id), "", cx)
            .ghost()
            .h_auto()
            .w_full()
            .p(t.space.compact)
            .accessibility_label(says(seat, goal))
            .child(body)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.cockpit_show(Some(id.clone()), window, cx);
            }))
            .into_any_element()
    }
}
