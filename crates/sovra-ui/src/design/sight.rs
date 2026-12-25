//! What of an element is in sight inside the areas that scroll around it, and
//! moving such an area without a mouse.

use gpui_kit::{
    App, Bounds, IntoElement, Pixels, ScrollHandle, Styled as _, Window, canvas, point, px,
};

/// What rounding between the layout and the screen may take from an edge.
const SLACK: Pixels = px(1.);

/// Where an element was drawn, and the part of the window it could be seen in:
/// what every scrolling area around it leaves open.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sight {
    drawn: Bounds<Pixels>,
    open: Bounds<Pixels>,
}

impl Sight {
    fn anything_shows(self) -> bool {
        self.open.size.width > SLACK && self.open.size.height > SLACK
    }

    /// Whether its top edge is in sight.
    #[must_use]
    pub fn shows_start(self) -> bool {
        self.anything_shows()
            && self.drawn.top() >= self.open.top() - SLACK
            && self.drawn.top() < self.open.bottom() - SLACK
    }

    /// Whether its bottom edge is in sight.
    #[must_use]
    pub fn shows_end(self) -> bool {
        self.anything_shows()
            && self.drawn.bottom() <= self.open.bottom() + SLACK
            && self.drawn.bottom() > self.open.top() + SLACK
    }

    /// How far what is drawn has to move for its top edge to be the first
    /// thing in sight.
    #[must_use]
    pub fn to_start(self) -> Pixels {
        self.open.top() - self.drawn.top()
    }

    /// How far what is drawn has to move for its bottom edge to be the last
    /// thing in sight.
    #[must_use]
    pub fn to_end(self) -> Pixels {
        self.open.bottom() - self.drawn.bottom()
    }

    /// The shortest way to where all of it is in sight, or its start when it
    /// is taller than what is open.
    #[must_use]
    pub fn into_view(self) -> Pixels {
        if self.shows_start() && self.shows_end() {
            Pixels::ZERO
        } else if self.drawn.top() < self.open.top()
            || self.drawn.size.height > self.open.size.height
        {
            self.to_start()
        } else {
            self.to_end()
        }
    }
}

/// Tells `seen` what of the element it is placed in is in sight, each time
/// that element is painted. Place it as a child of a `relative()` element.
pub fn sight_probe(seen: impl FnOnce(Sight, &mut Window, &mut App) + 'static) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        // Painted and not only laid out: what was measured was on screen.
        move |drawn, (), window, cx| {
            let open = window.content_mask().bounds;
            seen(Sight { drawn, open }, window, cx);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Moves what is in a scrolling area by `down`, never past either end.
pub fn scroll_by(scroll: &ScrollHandle, down: Pixels) {
    let offset = scroll.offset();
    let top = (offset.y + down)
        .min(Pixels::ZERO)
        .max(-scroll.max_offset().y);
    scroll.set_offset(point(offset.x, top));
}

/// Moves the words for a reader without a mouse. `false` for any other key.
pub fn scroll_by_key(key: &str, line: Pixels, scroll: &ScrollHandle) -> bool {
    let page = scroll.bounds().size.height - line;
    let down = match key {
        "up" => line,
        "down" => -line,
        "pageup" => page,
        "pagedown" => -page,
        "home" => -scroll.offset().y,
        "end" => -scroll.max_offset().y - scroll.offset().y,
        _ => return false,
    };
    scroll_by(scroll, down);
    true
}

#[cfg(test)]
mod tests {
    use gpui_kit::size;

    use super::*;

    /// What is `tall` and drawn from `top`, in an area from 100 to 300.
    fn at(top: f32, tall: f32) -> Sight {
        let from =
            |y: f32, height: f32| Bounds::new(point(px(0.), px(y)), size(px(50.), px(height)));
        Sight {
            drawn: from(top, tall),
            open: from(100., 200.),
        }
    }

    #[test]
    fn an_edge_is_in_sight_only_inside_what_is_open() {
        let edges = |sight: Sight| (sight.shows_start(), sight.shows_end());
        assert_eq!(edges(at(150., 50.)), (true, true));
        assert_eq!(edges(at(100., 200.)), (true, true), "it fits exactly");
        assert_eq!(edges(at(100., 500.)), (true, false));
        assert_eq!(edges(at(-200., 500.)), (false, true));
        assert_eq!(edges(at(-100., 500.)), (false, false), "only its middle");
        // Out of sight, and touching from outside.
        assert_eq!(edges(at(400., 50.)), (false, false));
        assert_eq!(edges(at(300., 50.)), (false, false));
        assert_eq!(edges(at(50., 50.)), (false, false));
        // An area squeezed to nothing shows nothing.
        let mut squeezed = at(150., 50.);
        squeezed.open.size.height = px(0.);
        assert_eq!(edges(squeezed), (false, false));
    }

    #[test]
    fn it_moves_no_further_than_it_has_to() {
        assert_eq!(at(150., 50.).into_view(), px(0.));
        assert_eq!(at(280., 50.).into_view(), px(-30.));
        assert_eq!(at(60., 50.).into_view(), px(40.));
        // Taller than what is open: from its start.
        assert_eq!(at(280., 500.).into_view(), px(-180.));
        assert_eq!(at(-200., 500.).to_end(), px(0.));
    }
}
