//! The screen with no session in front: "Nothing needs you" with what everyone
//! is working on, or **All sessions** when the person asked for the list while
//! something waits. The heading with its round mark, then one row a session in
//! four columns, as the chosen drawing has them. A narrow page takes the
//! drawing's phone shape: closer together, and a row says what its session is
//! doing without what it is for.
//!
//! The line that starts a session is not drawn here. The page puts it after
//! this block and pins it to its foot (`page.rs`, `cockpit_start_box`); this
//! block is what scrolls over it.

use super::*;
use gpui_kit::FontWeight;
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
    pub(super) fn cockpit_calm(&self, shown: &CalmShown, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let narrow = self.cockpit.width == design::WidthClass::Compact;
        let calm = &shown.calm;
        let clear = calm.kind == CalmKind::AllClear;
        let muted = cx.theme().muted_foreground;
        // A tick in a whole circle for all clear; a grid in a dashed one
        // otherwise, so the two are told apart without their colour.
        let (edge, ink) = if clear {
            (cx.theme().success, cx.theme().success)
        } else {
            (t.cockpit.control_edge, muted)
        };
        let round = h_flex()
            .flex_shrink_0()
            .size(t.cockpit.calm_mark)
            .items_center()
            .justify_center()
            .rounded(t.radius.pill)
            .border_2()
            .border_color(edge)
            .when(!clear, gpui_kit::Styled::border_dashed)
            .child(
                Icon::new(if clear {
                    IconName::Check
                } else {
                    IconName::LayoutGrid
                })
                .size(t.cockpit.calm_sign)
                .text_color(ink),
            );
        let line = div()
            .id("code-cockpit-calm-line")
            .test_support()
            .role(Role::Status)
            .aria_label(calm.line.clone())
            .max_w_full()
            .min_w_0()
            .whitespace_normal()
            .child(calm.line.clone());
        let head = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(if narrow {
                t.cockpit.band_pad
            } else {
                t.cockpit.rail_pad
            })
            .child(round)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(t.space.compact)
                    .child(
                        div()
                            .id("code-cockpit-calm-heading")
                            .test_support()
                            .role(Role::Heading)
                            .aria_label(calm.heading)
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::PageTitle, cx)
                            .child(calm.heading),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .items_center()
                            .gap_x(t.space.compact)
                            .gap_y(t.space.hair)
                            .sovra_text(TextRole::Body, cx)
                            .text_color(t.text_secondary)
                            .child(line)
                            // A link in the sentence, as the drawing has it:
                            // underlined, so it is not told by its colour alone.
                            .children((calm.kind == CalmKind::AllSessions).then(|| {
                                design::text_button("code-cockpit-head", "", cx)
                                    .sovra_text(TextRole::Body, cx)
                                    .text_color(cx.theme().link)
                                    .accessibility_label("Back to what needs you")
                                    .tooltip("Show the session that has waited longest")
                                    .child(div().underline().child("Back to what needs you"))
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
            // No width of its own: a row reaches past the words on both sides,
            // as far as it is padded, so the words line up with the heading.
            v_flex()
                .id("code-cockpit-calm-rows")
                .test_support()
                .role(Role::List)
                .aria_label("What everyone is working on")
                .min_w_0()
                .child(
                    div()
                        .pb(t.space.snug)
                        .sovra_text(TextRole::Caption, cx)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(muted)
                        .child("What everyone is working on"),
                )
                .children(shown.rows.iter().enumerate().map(|(index, (seat, goal))| {
                    Self::cockpit_calm_row(index, seat, goal.as_deref(), narrow, cx)
                }))
        });
        v_flex()
            .id("code-cockpit-calm")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("{}. {}", calm.heading, calm.line))
            .w_full()
            .min_w_0()
            .max_w(t.cockpit.column_width)
            .mx_auto()
            .flex_shrink_0()
            // With the page's own room over this block, the heading stands as
            // far under the seats as the drawing has it.
            .gap(if narrow { t.cockpit.gap } else { t.space.large })
            .pt(if narrow {
                t.space.compact
            } else {
                t.cockpit.rail_pad
            })
            .pb(t.cockpit.gap)
            .child(head)
            .children(list)
            // SLOT, start pill: nothing follows the list here. The pill that
            // starts a session is the page's, after this block and pinned to the
            // foot of the column, so this block scrolls and the pill stays.
            .into_any_element()
    }

    /// One session in four columns: its program's mark in the ring of its state,
    /// the name of its work over who does it, then what it is for over what it
    /// is doing. The fourth, how much it changed, waits for Sovra to count the
    /// lines. A hairline parts it from the row before. Pressing it puts it in
    /// front. A `narrow` page leaves what it is for to the row's spoken name
    /// and stands its lines closer.
    fn cockpit_calm_row(
        index: usize,
        seat: &Seat,
        goal: Option<&str>,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let muted = cx.theme().muted_foreground;
        let one_line = |text: String, role: TextRole, cx: &App| {
            div()
                .w_full()
                .min_w_0()
                .truncate()
                .sovra_text(role, cx)
                .child(text)
        };
        let who = v_flex()
            .min_w_0()
            .max_w_full()
            .flex_shrink(1.)
            .items_start()
            // Names stand in a column of one width, so what each session is
            // doing starts at the same place down the list.
            .w(t.cockpit.calm_name_width)
            .id(SharedString::from(format!(
                "code-cockpit-calm-name-{}",
                seat.id
            )))
            .test_support()
            .child(
                one_line(seat.title.clone(), TextRole::Detail, cx)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(one_line(seat.who.clone(), TextRole::Caption, cx).text_color(muted));
        let what = v_flex()
            .min_w_0()
            .items_start()
            // Where the page is too narrow for both, this goes under the name.
            .flex_basis(t.cockpit.seat_min_width)
            .flex_grow(1.)
            .children(goal.filter(|_| !narrow).map(|goal| {
                one_line(goal.to_owned(), TextRole::Detail, cx)
                    .id(SharedString::from(format!(
                        "code-cockpit-calm-goal-{}",
                        seat.id
                    )))
                    .test_support()
                    .font_weight(FontWeight::MEDIUM)
            }))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Note, cx)
                    .text_color(t.text_secondary)
                    .child(seat.doing.clone()),
            );
        let body = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            // The drawing keeps a column a little wider than the mark for it,
            // so the names start further from it than they do from each other.
            .gap(if narrow {
                t.cockpit.inset
            } else {
                t.space.medium
            })
            .text_color(cx.theme().foreground)
            .child(presence::ring(
                "calm",
                seat,
                design::AvatarSize::Calm,
                Surface::Canvas,
            ))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap_x(t.cockpit.inset)
                    .child(who)
                    .child(what),
            );
        let id = seat.id.clone();
        let row = gpui_kit::Styled::rounded(
            design::button(format!("code-cockpit-calm-row-{}", seat.id), "", cx),
            t.cockpit.row_radius,
        )
        .ghost()
        .h_auto()
        .w_full()
        .justify_start()
        .py(if narrow {
            t.cockpit.gap_small
        } else {
            t.cockpit.inset_seat
        })
        .px(t.cockpit.gap)
        .accessibility_label(says(seat, goal))
        .child(body)
        .on_click(cx.listener(move |view, _, window, cx| {
            view.cockpit_show(Some(id.clone()), window, cx);
        }));
        // The hairline is the row's own top edge, and the row reaches as far
        // past its words as it is padded.
        div()
            .mx(-t.cockpit.gap)
            .when(index > 0, |row| {
                row.border_t_1().border_color(cx.theme().border)
            })
            .child(row)
            .into_any_element()
    }
}
