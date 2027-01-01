//! The presence bar: one seat for every session of the project, in the order of
//! their numbers, so nothing moves when one of them starts needing the person.

use super::*;

/// What a seat says to a screen reader, and as its tooltip: who, where, how it
/// stands and what it is doing.
fn says(seat: &Seat) -> String {
    let verb = if seat.front { "Showing" } else { "Show" };
    let mut words = format!("{verb} {} in {}. {}", seat.who, seat.place, seat.pill);
    if !seat.doing.trim().is_empty() {
        words.push_str(". ");
        words.push_str(seat.doing.trim());
    }
    words
}

/// The round mark of a session: its number in a ring of its state's colour, with
/// the state's own mark on it. Colour is never the only sign: the mark's shape
/// says the state too.
pub(super) fn ring(seat: &Seat, size: gpui_kit::Rems, cx: &App) -> gpui_kit::Div {
    let t = design::tokens(cx);
    div()
        .relative()
        .flex_shrink_0()
        .size(size)
        .child(
            h_flex()
                .size_full()
                .items_center()
                .justify_center()
                .rounded(t.radius.pill)
                .border_2()
                .border_color(tone(seat.need, seat.state, cx))
                .sovra_text(TextRole::Caption, cx)
                .child(
                    seat.number
                        .map_or_else(|| "·".to_owned(), |number| number.to_string()),
                ),
        )
        .child(
            div()
                .absolute()
                .bottom_0()
                .right_0()
                .rounded(t.radius.pill)
                .sovra_surface(Surface::Chrome, cx)
                .child(mark(seat.need, seat.state, cx)),
        )
}

impl CodeView {
    /// The row of seats. It scrolls sideways when there are many, and moves by
    /// itself only to bring a newly shown seat into view.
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
        let row = h_flex()
            .id("code-cockpit-presence")
            .test_support()
            .role(Role::List)
            .aria_label("Sessions of this project")
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_stretch()
            .gap(t.space.hair)
            .px(t.space.small)
            .py(t.space.compact)
            .sovra_surface(Surface::Chrome, cx)
            .border_b_1()
            .border_color(cx.theme().border)
            .overflow_x_scroll()
            .track_scroll(&self.cockpit.presence);
        if seats.is_empty() {
            return row
                .child(
                    agents::caption(
                        "No sessions in this project yet. New session starts one.",
                        cx,
                    )
                    .id("code-cockpit-no-seats")
                    .test_support(),
                )
                .into_any_element();
        }
        row.children(seats.iter().map(|seat| self.cockpit_seat(seat, cx)))
            .into_any_element()
    }

    /// One session: its ring, where it works, who it is and what it is doing. A
    /// narrow page keeps the ring and, with a little more room, the place.
    fn cockpit_seat(&self, seat: &Seat, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let width = self.cockpit.width;
        let full = width >= design::WidthClass::Expanded;
        let ring = ring(seat, t.cockpit.ring, cx);
        let mut body = h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .child(ring);
        if width >= design::WidthClass::Medium {
            let mut words = v_flex().flex_1().min_w_0().items_start().child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Item, cx)
                    .child(seat.place.clone()),
            );
            if full {
                words = words
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(seat.who.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .line_clamp(2)
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(seat.doing.clone()),
                    );
            }
            body = body.child(words);
        }
        let id = seat.id.clone();
        let button = design::button(format!("code-cockpit-seat-{}", seat.id), "", cx)
            .ghost()
            .h_auto()
            .flex_shrink_0()
            .p(t.space.compact)
            .accessibility_label(says(seat))
            .tooltip(says(seat))
            .selected(seat.front)
            .toggled(seat.front)
            .child(body)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.cockpit_show(Some(id.clone()), window, cx);
            }));
        if full {
            // Seats share a wide page, each up to the width a name reads at.
            button
                .flex_grow(1.)
                .flex_basis(t.cockpit.seat_min_width)
                .max_w(t.cockpit.seat_width)
                .into_any_element()
        } else {
            button.max_w(t.cockpit.seat_width).into_any_element()
        }
    }
}
