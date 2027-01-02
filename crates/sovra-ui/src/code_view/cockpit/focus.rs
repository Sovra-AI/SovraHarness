//! The focus band: who the session in front is, where it works, what it is for
//! and what was last said, with the way to the next one that waits.

use super::*;
use sovra_core::code::cockpit::{Context as Said, GoalLine, waited};

/// Said for a session nobody gave a goal or a first request.
const NO_GOAL: &str = "No goal yet. Give it something to do.";

/// The state pill in words: "Needs you · waiting 4 min", or without a time when
/// none was measured in this run. Where the page is narrow (`short`) it is the
/// drawing's short form, "Needs you · 4 min".
fn pill_words(pill: (&str, Option<u32>), short: bool) -> String {
    match pill {
        (words, Some(minutes)) if short => format!("{words} · {}", waited(minutes)),
        (words, Some(minutes)) => format!("{words} · waiting {}", waited(minutes)),
        (words, None) => words.to_owned(),
    }
}

/// The line under the goal: whose words they are, and the words.
fn context_line(context: &Said) -> Option<(&'static str, String)> {
    match context {
        Said::YouLastSaid(words) => Some(("You last said", format!("“{words}”"))),
        Said::LastStep(words) => Some(("Last step", words.clone())),
        Said::ItSaid(words) => Some(("It said", words.clone())),
        Said::Nothing => None,
    }
}

impl CodeView {
    /// The header of the session in front.
    pub(super) fn cockpit_focus_band(
        &self,
        front: &Front,
        shown: &Shown,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let compact = self.cockpit.width == design::WidthClass::Compact;
        let focus = &front.focus;
        let more_open = self.cockpit.more.as_deref() == Some(front.id.as_str());
        let first_row = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap_x(t.cockpit.gap)
            .gap_y(t.space.compact)
            .child(
                // The name stands out; what it runs on is said quieter after it.
                h_flex()
                    .id("code-cockpit-who")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(focus.who.clone())
                    .min_w_0()
                    .max_w_full()
                    .overflow_hidden()
                    .sovra_text(TextRole::Title, cx)
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w_full()
                            .truncate()
                            .child(focus.name.clone()),
                    )
                    .children(focus.model.clone().map(|model| {
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(" · {model}"))
                    })),
            )
            .child(Self::cockpit_pill(
                front,
                self.cockpit.width < design::WidthClass::Expanded,
                cx,
            ))
            .child(Self::cockpit_place(focus, cx));
        let goal = focus.goal.text().unwrap_or(NO_GOAL).to_owned();
        let mut words =
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.cockpit.fact_gap)
                .child(Self::cockpit_fact(
                    "code-cockpit-goal",
                    "Goal",
                    &goal,
                    matches!(focus.goal, GoalLine::None),
                    // One line while the band is at rest. A longer goal is read whole
                    // with the other ways on open (More), and under the pointer.
                    (!more_open).then_some(1),
                    cx,
                ));
        // A narrow page keeps the goal and folds the line under it away with
        // the other ways on. So does a snug one: what was last said or done
        // is the newest rows of the conversation right under the card, and
        // that conversation needs the room.
        let folded = compact || self.cockpit_snug();
        if let Some((whose, said)) = context_line(&focus.context).filter(|_| !folded || more_open) {
            words = words.child(Self::cockpit_fact(
                "code-cockpit-context",
                whose,
                &said,
                true,
                (!more_open).then_some(2),
                cx,
            ));
        }
        let main = v_flex()
            .flex_1()
            .min_w_0()
            .gap(t.space.small)
            .child(first_row)
            .child(words);
        let ring_size = if compact {
            design::AvatarSize::Seat
        } else {
            design::AvatarSize::Front
        };
        // The arc of a working session goes round here, where it is the one mark.
        let ring =
            || presence::ring("focus", &front.seat, ring_size, Surface::Canvas).turning(true);
        let turn = Self::cockpit_turn(front, shown, more_open, cx);
        // Two rows until the page is wide enough for one: the name and state
        // first, the way on under them.
        let head = if self.cockpit.width < design::WidthClass::Expanded {
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_start()
                        .gap(t.space.small)
                        .child(ring())
                        .child(main),
                )
                .child(turn)
        } else {
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.cockpit.band_pad)
                .child(ring())
                .child(main)
                .child(turn)
        };
        v_flex()
            .id("code-cockpit-focus")
            .test_support()
            .role(Role::Group)
            .aria_label(format!(
                "In front: {} in {}. {}",
                focus.who,
                focus.place.name,
                pill_words(focus.pill, false)
            ))
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(head)
            .children(more_open.then(|| Self::cockpit_ways_on(front, cx)))
            .into_any_element()
    }

    /// How it stands, and for how long it has waited.
    fn cockpit_pill(front: &Front, short: bool, cx: &App) -> AnyElement {
        // The shape before the words says the state; its colour is not the only sign.
        design::tone_pill(
            "code-cockpit-pill",
            design::Standing::of(front.seat.need, front.seat.state),
            pill_words(front.focus.pill, short),
            None,
            cx,
        )
        // Read aloud in full at every width.
        .aria_label(pill_words(front.focus.pill, false))
        .into_any_element()
    }

    /// Where it works: the folder by name, and its branch.
    fn cockpit_place(focus: &Focus, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let place = &focus.place;
        let says = match (&place.branch, place.own_copy) {
            (Some(branch), true) => {
                format!("Works in its own copy {} on branch {branch}", place.name)
            }
            (Some(branch), false) => format!("Works in the {} on branch {branch}", place.name),
            (None, true) => format!("Works in its own copy {}", place.name),
            (None, false) => format!("Works in the {}", place.name),
        };
        h_flex()
            .id("code-cockpit-place")
            .test_support()
            .role(Role::Note)
            .aria_label(says)
            .min_w_0()
            .max_w_full()
            .items_center()
            .gap(t.cockpit.gap_small)
            .min_h(t.cockpit.pill_height)
            .px(t.cockpit.chip_pad)
            .rounded(t.cockpit.chip_radius)
            .border_1()
            .border_color(cx.theme().border)
            .text_color(t.text_secondary)
            .child(Icon::new(IconName::GitBranch).small().flex_shrink_0())
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Small, cx)
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(cx.theme().foreground)
                    .child(place.name.clone()),
            )
            .children(place.branch.clone().map(|branch| {
                div()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Fine, cx)
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_color(cx.theme().muted_foreground)
                    .child(branch)
            }))
            .into_any_element()
    }

    /// One named line: what it names in a narrow column, then the words.
    fn cockpit_fact(
        id: &'static str,
        name: &'static str,
        words: &str,
        dim: bool,
        lines: Option<usize>,
        cx: &App,
    ) -> AnyElement {
        let t = design::tokens(cx);
        // Cut to a line or two, its line breaks go too: each would start a line
        // of its own past the cut, and words of many short lines would push the
        // card off the page. Its label keeps them.
        let shown = if lines.is_some() {
            words.split_whitespace().collect::<Vec<_>>().join(" ")
        } else {
            words.to_owned()
        };
        h_flex()
            .id(id)
            .test_support()
            .role(Role::Note)
            .aria_label(format!("{name}: {words}"))
            // Cut to its lines, all of it is still one rest of the pointer away.
            .when(lines.is_some(), |fact| {
                fact.tooltip(design::says(words.to_owned()))
            })
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.cockpit.gap)
            .child(
                div()
                    .w(t.cockpit.label_width)
                    .flex_shrink_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().muted_foreground)
                    .child(name),
            )
            .child(
                // The words end in an ellipsis inside their column, never cut
                // through a letter at the pane's edge.
                div().flex_1().min_w_0().overflow_hidden().child(
                    div()
                        .w_full()
                        .min_w_0()
                        .sovra_text(TextRole::Detail, cx)
                        .when(dim, |words| words.text_color(t.text_secondary))
                        .map(|words| match lines {
                            Some(1) => words.truncate(),
                            Some(lines) => {
                                words.whitespace_normal().line_clamp(lines).text_ellipsis()
                            }
                            None => words.whitespace_normal(),
                        })
                        .child(shown),
                ),
            )
            .into_any_element()
    }

    /// Its place among what waits, the one before and the next, and the other
    /// ways on.
    fn cockpit_turn(
        front: &Front,
        shown: &Shown,
        more_open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let (place, total) = front.focus.position;
        let position: AnyElement = match (place, total) {
            (Some(index), total) => {
                let words = format!("Needs you {} of {total}", index + 1);
                div()
                    .id("code-cockpit-position")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(words.clone())
                    .flex_shrink_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().muted_foreground)
                    .child(words)
                    .into_any_element()
            }
            (None, 0) => div()
                .id("code-cockpit-position")
                .test_support()
                .role(Role::Status)
                .aria_label("Nobody is waiting")
                .flex_shrink_0()
                .sovra_text(TextRole::Caption, cx)
                .text_color(cx.theme().muted_foreground)
                .child("Nobody is waiting")
                .into_any_element(),
            // It does not wait itself, and others do: the way back to them.
            (None, total) => design::button(
                "code-cockpit-head",
                format!("Back to what needs you ({total})"),
                cx,
            )
            .small()
            .accessibility_label(match total {
                1 => "Back to the session that needs you".to_owned(),
                total => format!("Back to the first of {total} sessions that need you"),
            })
            .on_click(cx.listener(|view, _, window, cx| {
                view.cockpit_feed(Input::Head, window, cx);
            }))
            .into_any_element(),
        };
        let nobody = shown.queue.is_empty();
        let id = front.id.clone();
        let round = |id: &'static str, icon: IconName, name: &'static str, cx: &App| {
            design::round_fill_button(id, icon, t.cockpit.turn_button, name, cx)
        };
        h_flex()
            .flex_shrink_0()
            .max_w_full()
            .flex_wrap()
            .items_center()
            .gap(t.space.snug)
            .child(position)
            .child(
                round(
                    "code-cockpit-previous",
                    IconName::ChevronLeft,
                    "Previous session that needs you",
                    cx,
                )
                .tooltip("Previous (K)")
                .disabled(nobody)
                .on_click(cx.listener(|view, _, window, cx| {
                    view.cockpit_step(false, window, cx);
                })),
            )
            .child(
                round(
                    "code-cockpit-next",
                    IconName::ChevronRight,
                    "Next session that needs you",
                    cx,
                )
                .tooltip("Later, show the next one (J)")
                .disabled(nobody)
                .on_click(cx.listener(|view, _, window, cx| {
                    view.cockpit_step(true, window, cx);
                })),
            )
            .child(
                // Not in the drawing: the only way to the whole goal, the full
                // conversation and the list of sessions, drawn as one of the set.
                round(
                    "code-cockpit-more",
                    IconName::Ellipsis,
                    if more_open {
                        "Hide the other ways on"
                    } else {
                        "More: the whole goal, the full conversation, or manage sessions"
                    },
                    cx,
                )
                .tooltip("Read the whole goal, open the full conversation, or manage sessions")
                .selected(more_open)
                .toggled(more_open)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if view.cockpit.more.take().is_none() {
                        view.cockpit.more = Some(id.clone());
                    }
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    /// Behind **More**: the whole conversation of this session, and the list of
    /// every session.
    fn cockpit_ways_on(front: &Front, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let id = front.id.clone();
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .justify_end()
            .gap(t.space.small)
            .child(
                design::button("code-cockpit-open-session", "Open full conversation", cx)
                    .small()
                    .icon(IconName::MessageSquare)
                    .accessibility_label(format!("Open the full conversation of {}", front.name))
                    .tooltip("Everything this session said and did, and every choice it offers")
                    .on_click(cx.listener(move |view, _, _, cx| view.open_agent(&id, cx))),
            )
            .child(
                design::button("code-cockpit-manage", "Manage sessions", cx)
                    .small()
                    .icon(IconName::LayoutGrid)
                    .tooltip("Open Sessions: rename, archive and start sessions")
                    .on_click(cx.listener(|view, _, _, cx| view.show_agents(cx))),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::pill_words;

    #[test]
    fn the_pill_says_how_long_in_full_and_shorter_where_the_page_is_narrow() {
        assert_eq!(
            pill_words(("Needs you", Some(4)), false),
            "Needs you · waiting 4 min"
        );
        assert_eq!(
            pill_words(("Needs you", Some(4)), true),
            "Needs you · 4 min"
        );
        // No time was measured: the state alone, at every width.
        assert_eq!(pill_words(("Working", None), false), "Working");
        assert_eq!(pill_words(("Working", None), true), "Working");
    }
}
