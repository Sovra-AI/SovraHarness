//! The presence bar: one seat for every session of the project, in the order of
//! their numbers, so nothing moves when one of them starts needing the person.

use super::*;

/// What a seat says to a screen reader, and as its tooltip: who, where, how it
/// stands and what it is doing.
fn says(seat: &Seat) -> String {
    let verb = if seat.front { "Showing" } else { "Show" };
    let mut words = format!("{verb} {} in {}", seat.who, seat.place);
    // The seat's first line is the name of its work. Where that is not the
    // place already said, it is said too: what is read is also what is heard.
    if seat.title != seat.place {
        words.push_str(", named ");
        words.push_str(seat.title.trim());
    }
    words.push_str(". ");
    words.push_str(seat.pill);
    if !seat.doing.trim().is_empty() {
        words.push_str(". ");
        words.push_str(seat.doing.trim());
    }
    words
}

/// The round mark of a session: its program's letters in the ring of its state,
/// with a badge when it needs the person, is stuck or is ready. `place` names
/// where on the page the mark stands, so two marks of one session are told
/// apart; `on` is the surface behind it. Colour is never the only sign: the
/// ring's pattern and the badge's shape say the state too.
pub(super) fn ring(
    place: &str,
    seat: &Seat,
    size: design::AvatarSize,
    on: Surface,
) -> design::Avatar {
    design::avatar(
        format!("code-cockpit-{place}-mark-{}", seat.id),
        seat.engine.as_deref(),
        size,
    )
    .standing(design::Standing::of(seat.need, seat.state))
    .on(on)
}

impl CodeView {
    /// The row of seats. It scrolls sideways when there are many, and moves by
    /// itself only to bring a newly shown seat into view. Where the seats do not
    /// all fit, the bar ends with the way to every session in a list.
    pub(super) fn cockpit_presence(
        &mut self,
        seats: &[Seat],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let front = self.cockpit.state.front.clone();
        if front != self.cockpit.revealed {
            if let Some(at) = seats.iter().position(|seat| seat.front) {
                self.cockpit.presence.scroll_to_item(at);
            }
            self.cockpit.revealed = front;
        }
        let more = self.seats_overflow(seats.len(), cx);
        // The drawing's bar: 82 high at the least, six over the seats and
        // nothing under them, so the tab of the seat in front meets the page.
        let row = h_flex()
            .id("code-cockpit-presence")
            .test_support()
            .role(Role::List)
            .aria_label(readout::COCKPIT_SESSIONS)
            .flex_1()
            .min_w_0()
            .items_stretch()
            .gap(t.space.hair)
            .px(t.space.small)
            .pt(t.space.snug)
            .overflow_x_scroll()
            .track_scroll(&self.cockpit.presence);
        let row = if seats.is_empty() {
            row.items_center().child(
                agents::caption(
                    "No sessions in this project yet. New session starts one.",
                    cx,
                )
                .id("code-cockpit-no-seats")
                .test_support(),
            )
        } else {
            row.children(seats.iter().map(|seat| self.cockpit_seat(seat, cx)))
        };
        h_flex()
            .w_full()
            .min_w_0()
            .min_h(t.cockpit.presence_height)
            .flex_shrink_0()
            .items_stretch()
            .sovra_surface(Surface::Chrome, cx)
            .border_b_1()
            .border_color(cx.theme().border)
            // A sideways scroll over the seats moves the seats. Without this the
            // page under them would take the same movement as up and down, and
            // carry the bar away from the pointer.
            .on_scroll(|event: &gpui_kit::ScrollEvent, window, cx| {
                let delta = event.delta.pixel_delta(window.line_height());
                if delta.x.abs() > delta.y.abs() {
                    cx.stop_propagation();
                }
            })
            .child(row)
            .children(more.then(|| {
                let count = seats.len();
                design::button("code-cockpit-all-seats", "", cx)
                    .ghost()
                    .flex_shrink_0()
                    .h_auto()
                    .px(t.cockpit.inset)
                    .rounded(t.cockpit.line_radius)
                    .text_color(t.text_secondary)
                    .accessibility_label(format!("All {count}: show every session in a list"))
                    .tooltip("Show every session in a list")
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(t.space.compact)
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .sovra_text(TextRole::Caption, cx)
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .child(format!("All {count}")),
                            )
                            .child(Icon::new(IconName::ChevronRight).xsmall().flex_shrink_0()),
                    )
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.cockpit_show(None, window, cx);
                    }))
            }))
            .into_any_element()
    }

    /// Whether the bar has more seats than it shows at once. On a wide page a
    /// seat is never under the drawing's 192, so the count and the page's own
    /// width say it at once; a narrower seat is as wide as what it holds, and the
    /// row as it was last laid out says it.
    fn seats_overflow(&self, count: usize, cx: &App) -> bool {
        let t = design::tokens(cx);
        if count < 2 {
            return false;
        }
        let across = self.cockpit.room.map(|(across, _)| across);
        match across.filter(|_| self.cockpit.width >= design::WidthClass::Expanded) {
            Some(across) => {
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "a project has a handful of sessions, never millions"
                )]
                let count = count as f32;
                let seats = t.cockpit.seat_min_width.0 * count
                    + t.space.hair.0 * (count - 1.)
                    + t.space.small.0 * 2.;
                seats > design::from_points(across).0
            }
            None => self.cockpit.presence.max_offset().x.abs() > t.layout.hairline,
        }
    }

    /// One session: its program's mark in the ring of its state, the name of its
    /// work, who does it and what it is doing. The one in front is a tab in the
    /// colour of the page under it, with a violet line along its top. A narrow
    /// page keeps the mark and, with a little more room, the name.
    fn cockpit_seat(&self, seat: &Seat, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let width = self.cockpit.width;
        let full = width >= design::WidthClass::Expanded;
        let on = if seat.front {
            Surface::Canvas
        } else {
            Surface::Chrome
        };
        let mut body = h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.cockpit.inset_seat)
            .child(ring("seat", seat, design::AvatarSize::Seat, on));
        if width >= design::WidthClass::Medium {
            let idle = design::Standing::of(seat.need, seat.state) == design::Standing::Idle;
            let mut words = v_flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .when(idle, |words| words.opacity(t.cockpit.idle_opacity))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .truncate()
                        .sovra_text(TextRole::Small, cx)
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(seat.title.clone()),
                );
            if full {
                words = words
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .sovra_text(TextRole::Fine, cx)
                            .text_color(cx.theme().muted_foreground)
                            .child(seat.who.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .mt(t.space.hair)
                            .whitespace_normal()
                            .line_clamp(2)
                            .sovra_text(TextRole::Fine, cx)
                            .text_color(t.text_secondary)
                            .child(seat.doing.clone()),
                    );
            }
            body = body.child(words);
        }
        let id = seat.id.clone();
        // It is told by `toggled` and its name that this seat is the one showing;
        // the look of that is the tab round it, not the button's own chosen fill.
        // Under the pointer a seat takes the drawing's subtle ground, and the one
        // in front keeps the page's colour: the tab is its look at every moment.
        let (hover, pressed) = if seat.front {
            (design::unseen(), design::unseen())
        } else {
            (Surface::Subtle.ground(cx), Surface::Matte.ground(cx))
        };
        let button = design::button(format!("code-cockpit-seat-{}", seat.id), "", cx)
            .custom(
                gpui_kit::component::button::ButtonCustomVariant::new(cx)
                    .color(design::unseen())
                    .foreground(cx.theme().foreground)
                    .hover(hover)
                    .active(pressed),
            )
            .h_auto()
            .flex_1()
            .min_w_0()
            .items_start()
            .px(t.cockpit.gap)
            .pt(t.cockpit.inset_seat)
            .pb(t.space.hair)
            .rounded_t(t.cockpit.line_radius)
            .rounded_b(gpui_kit::Pixels::ZERO)
            .accessibility_label(says(seat))
            .tooltip(says(seat))
            .toggled(seat.front)
            .child(body)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.cockpit_show(Some(id.clone()), window, cx);
            }));
        let tab = h_flex()
            .relative()
            .flex_shrink_0()
            .min_w_0()
            .items_stretch()
            .rounded_t(t.cockpit.line_radius)
            .border_1()
            .border_b_0()
            .border_color(design::unseen())
            .when(seat.front, |tab| {
                tab.bg(Surface::Canvas.ground(cx))
                    .border_color(cx.theme().border)
            })
            .child(button)
            .children(seat.front.then(|| {
                div()
                    .absolute()
                    .top_0()
                    .left(t.cockpit.gap)
                    .right(t.cockpit.gap)
                    .h(t.space.hair)
                    .rounded_b(t.space.hair)
                    .bg(t.accent.violet_light)
            }));
        // A seat is never wider than `cockpit.seat_width`, and the seats stand
        // at the start of the bar: one session is one seat, as in the drawing,
        // not a tab across the whole bar.
        let tab = tab.max_w(t.cockpit.seat_width);
        if full {
            // Seats share the bar evenly up to that and never get under the
            // drawing's 192; past that the row scrolls.
            tab.flex_grow(1.)
                .flex_basis(t.cockpit.seat_min_width)
                .into_any_element()
        } else {
            tab.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seat(title: &str, front: bool) -> Seat {
        Seat {
            id: "one".into(),
            number: Some(1),
            title: title.into(),
            place: "project folder".into(),
            who: "#1 Claude".into(),
            name: "#1 Claude".into(),
            model: None,
            engine: Some("claude".into()),
            doing: "Asks to run npm test".into(),
            files: 0,
            need: Some(Need::Request),
            pill: "Needs you",
            state: AgentState::NeedsYou,
            front,
        }
    }

    #[test]
    fn a_seat_is_heard_by_the_name_it_shows() {
        // The first line of a seat is the name of its work; a screen reader
        // hears it with who does the work and where.
        assert_eq!(
            says(&seat("Fix the login form", false)),
            "Show #1 Claude in project folder, named Fix the login form. Needs you. \
             Asks to run npm test"
        );
        // A session that was never named shows its place, which is said once.
        assert_eq!(
            says(&seat("project folder", true)),
            "Showing #1 Claude in project folder. Needs you. Asks to run npm test"
        );
    }
}
