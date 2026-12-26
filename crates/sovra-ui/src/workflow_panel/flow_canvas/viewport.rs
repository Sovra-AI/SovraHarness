//! Pan and zoom for the workflow picture: maps grid units to the pane and back.
//!
//! Kept free of view state so the arithmetic is unit-tested without a window.
//! Where the picture is looking is held in grid units, not pixels, so it stays
//! put when the text size changes.

use gpui_kit::{Bounds, Pixels, Point, point, size};
use sovra_core::workflows::{FlowPoint, FlowRect};

/// A whole grid unit as a number to do arithmetic with.
pub(super) fn units(value: i32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "the layout keeps every coordinate within a million units, which f32 holds exactly"
    )]
    let value = value as f32;
    value
}

/// The whole grid unit nearest to a point on the grid.
pub(super) fn whole(value: f32) -> i32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "rounded, and clamped to the range the layout itself keeps places within"
    )]
    let value = value.round().clamp(-1_000_000., 1_000_000.) as i32;
    value
}

/// The even grid unit nearest to a point on the grid. Saved places are even,
/// so the middle of a box a person placed is still a whole unit.
pub(super) fn even(value: f32) -> i32 {
    whole(value / 2.) * 2
}

/// The smallest rectangle round a run of points.
pub(super) fn around(points: &[FlowPoint]) -> FlowRect {
    let Some(first) = points.first() else {
        return FlowRect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    };
    let (mut left, mut top, mut right, mut bottom) = (first.x, first.y, first.x, first.y);
    for point in points {
        left = left.min(point.x);
        top = top.min(point.y);
        right = right.max(point.x);
        bottom = bottom.max(point.y);
    }
    FlowRect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    }
}

/// Where the picture is looking: the grid point at the pane's top-left corner,
/// and how many times larger than life it is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct FlowView {
    pub(super) zoom: f32,
    pub(super) left: f32,
    pub(super) top: f32,
}

/// The measured pane: where it is in the window, and one grid unit at zoom 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Pane {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) unit: Pixels,
}

impl Pane {
    /// One grid unit on screen.
    pub(super) fn scale(self, view: FlowView) -> Pixels {
        self.unit * view.zoom
    }

    /// How many grid units the pane shows from side to side at zoom 1.
    pub(super) fn across(self) -> f32 {
        self.span(1.).0
    }

    /// Whether a rectangle fits in the pane with a unit clear round it,
    /// wherever it is now.
    pub(super) fn has_room_for(self, view: FlowView, rect: FlowRect) -> bool {
        let (across, down) = self.span(view.zoom);
        units(rect.width) + 2. <= across && units(rect.height) + 2. <= down
    }

    /// How many grid units the pane shows across and down.
    fn span(self, zoom: f32) -> (f32, f32) {
        let scale = self.unit * zoom;
        if scale <= Pixels::ZERO {
            return (0., 0.);
        }
        (
            self.bounds.size.width / scale,
            self.bounds.size.height / scale,
        )
    }

    /// The zoom at which `tall` grid units fill the pane from top to bottom.
    pub(super) fn zoom_for_height(self, tall: f32) -> f32 {
        let (_, down) = self.span(1.);
        if tall > 0. { down / tall } else { 1. }
    }

    pub(super) fn to_screen(self, view: FlowView, x: f32, y: f32) -> Point<Pixels> {
        let scale = self.scale(view);
        point(
            self.bounds.origin.x + scale * (x - view.left),
            self.bounds.origin.y + scale * (y - view.top),
        )
    }

    /// Where a rectangle of the picture is in the window.
    pub(super) fn rect(self, view: FlowView, rect: FlowRect) -> Bounds<Pixels> {
        let scale = self.scale(view);
        Bounds::new(
            self.to_screen(view, units(rect.x), units(rect.y)),
            size(scale * units(rect.width), scale * units(rect.height)),
        )
    }

    /// The point of the picture under a position in the window.
    pub(super) fn to_grid(self, view: FlowView, at: Point<Pixels>) -> (f32, f32) {
        let scale = self.scale(view);
        if scale <= Pixels::ZERO {
            return (view.left, view.top);
        }
        (
            view.left + (at.x - self.bounds.origin.x) / scale,
            view.top + (at.y - self.bounds.origin.y) / scale,
        )
    }

    /// Whether any of a rectangle is inside the pane. A line is a rectangle
    /// with no width or no height, and still counts.
    pub(super) fn sees(self, view: FlowView, rect: FlowRect) -> bool {
        let (across, down) = self.span(view.zoom);
        units(rect.right()) >= view.left
            && units(rect.x) <= view.left + across
            && units(rect.bottom()) >= view.top
            && units(rect.y) <= view.top + down
    }

    /// Whether all of a rectangle is inside the pane.
    #[cfg(test)]
    pub(super) fn holds(self, view: FlowView, rect: FlowRect) -> bool {
        let (across, down) = self.span(view.zoom);
        units(rect.x) >= view.left
            && units(rect.right()) <= view.left + across
            && units(rect.y) >= view.top
            && units(rect.bottom()) <= view.top + down
    }

    /// Whether a rectangle is inside the pane from side to side.
    pub(super) fn holds_across(self, view: FlowView, rect: FlowRect) -> bool {
        let (across, _) = self.span(view.zoom);
        units(rect.x) >= view.left && units(rect.right()) <= view.left + across
    }

    /// The view with the middle of `rect` in the middle of the pane from side
    /// to side, or its left edge in sight when the pane is too narrow for it.
    pub(super) fn centred_across(self, view: FlowView, rect: FlowRect) -> FlowView {
        let (across, _) = self.span(view.zoom);
        let middle = units(rect.x) + units(rect.width) / 2.;
        FlowView {
            left: (middle - across / 2.).min(units(rect.x)),
            ..view
        }
    }

    /// The view after the picture is dragged by `delta` on screen.
    pub(super) fn panned(self, view: FlowView, delta: Point<Pixels>) -> FlowView {
        let scale = self.scale(view);
        if scale <= Pixels::ZERO {
            return view;
        }
        FlowView {
            left: view.left - delta.x / scale,
            top: view.top - delta.y / scale,
            ..view
        }
    }

    /// Zooms by `factor` keeping the point under `anchor` still, as maps do.
    pub(super) fn zoomed_about(
        self,
        view: FlowView,
        anchor: Point<Pixels>,
        factor: f32,
        limits: (f32, f32),
    ) -> FlowView {
        if !factor.is_finite() || factor <= 0. {
            return view;
        }
        let (x, y) = self.to_grid(view, anchor);
        let zoom = (view.zoom * factor).clamp(limits.0, limits.1);
        let scale = self.unit * zoom;
        if scale <= Pixels::ZERO {
            return view;
        }
        FlowView {
            zoom,
            left: x - (anchor.x - self.bounds.origin.x) / scale,
            top: y - (anchor.y - self.bounds.origin.y) / scale,
        }
    }

    /// The view that shows the whole picture with `margin` units clear round
    /// it, as large as `limits` allow. It starts at the top, because a
    /// workflow reads from the top down. A picture too large to fit at the
    /// smallest zoom is shown from its first box, `first`.
    ///
    /// Across, the middle of `steps` is put in the middle of the pane, as far
    /// as that keeps the whole picture in sight. The steps are what a person
    /// reads, so they sit in the middle whether or not there is anything
    /// beside them, such as the lane of what can be put back.
    pub(super) fn fitted(
        self,
        picture: FlowRect,
        steps: FlowRect,
        first: FlowRect,
        margin: f32,
        limits: (f32, f32),
    ) -> FlowView {
        let wide = units(picture.width) + margin * 2.;
        let tall = units(picture.height) + margin * 2.;
        let (across, down) = self.span(1.);
        let fit = if wide > 0. && tall > 0. {
            (across / wide).min(down / tall)
        } else {
            limits.1
        };
        let zoom = if fit.is_finite() && fit > 0. {
            fit.clamp(limits.0, limits.1)
        } else {
            limits.1
        };
        let (across, _) = self.span(zoom);
        let left = if wide <= across {
            let middle = units(steps.x) + units(steps.width) / 2.;
            // Never so far that an edge of the picture leaves the pane.
            (middle - across / 2.).clamp(
                units(picture.right()) + margin - across,
                units(picture.x) - margin,
            )
        } else {
            // The first box in the middle, without running past either side.
            let middle = units(first.x) + units(first.width) / 2.;
            (middle - across / 2.).clamp(
                units(picture.x) - margin,
                units(picture.right()) + margin - across,
            )
        };
        FlowView {
            zoom,
            left,
            top: units(picture.y) - margin,
        }
    }

    /// The view moved just far enough to hold `rect` with `margin` units
    /// clear. A rectangle larger than the pane is shown from its top-left.
    pub(super) fn revealing(self, view: FlowView, rect: FlowRect, margin: f32) -> FlowView {
        let (across, down) = self.span(view.zoom);
        let along = |start: f32, length: f32, from: f32, room: f32| {
            let (low, high) = (start - margin, start + length + margin);
            if high - low > room || low < from {
                low.min(start)
            } else if high > from + room {
                high - room
            } else {
                from
            }
        };
        FlowView {
            left: along(units(rect.x), units(rect.width), view.left, across),
            top: along(units(rect.y), units(rect.height), view.top, down),
            ..view
        }
    }

    /// The part of a wheel's `delta` that still shows more of the picture.
    /// Along each axis, a turn towards an edge of the picture that is already
    /// in the pane, with `margin` units clear, is dropped: there is nothing
    /// more to see that way. When nothing is left, the wheel is for whatever
    /// holds the picture, so a short pane scrolls on past it.
    pub(super) fn wheel_shows_more(
        self,
        view: FlowView,
        picture: FlowRect,
        margin: f32,
        delta: Point<Pixels>,
    ) -> Point<Pixels> {
        let (across, down) = self.span(view.zoom);
        let more = |turn: Pixels, from: f32, start: i32, end: i32, room: f32| {
            // A turn the positive way brings what is before the view into it.
            let before = turn > Pixels::ZERO && from > units(start) - margin;
            let after = turn < Pixels::ZERO && from + room < units(end) + margin;
            if before || after { turn } else { Pixels::ZERO }
        };
        point(
            more(delta.x, view.left, picture.x, picture.right(), across),
            more(delta.y, view.top, picture.y, picture.bottom(), down),
        )
    }

    /// The view pulled back so at least `keep` units of the picture stay in
    /// the pane. Without this a long drag loses the picture altogether.
    pub(super) fn within_reach(self, view: FlowView, picture: FlowRect, keep: f32) -> FlowView {
        let (across, down) = self.span(view.zoom);
        let hold = |from: f32, start: i32, end: i32, room: f32| {
            let keep = keep.min(room / 2.).max(0.);
            let (low, high) = (units(start) - room + keep, units(end) - keep);
            if low <= high {
                from.clamp(low, high)
            } else {
                from
            }
        };
        FlowView {
            left: hold(view.left, picture.x, picture.right(), across),
            top: hold(view.top, picture.y, picture.bottom(), down),
            ..view
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    fn pane() -> Pane {
        Pane {
            bounds: Bounds::new(point(px(100.), px(50.)), size(px(1000.), px(500.))),
            unit: px(10.),
        }
    }

    fn rect(x: i32, y: i32, width: i32, height: i32) -> FlowRect {
        FlowRect {
            x,
            y,
            width,
            height,
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn a_picture_is_centred_or_shown_from_its_left_edge() {
        let look = |left| FlowView {
            zoom: 1.,
            left,
            top: 7.,
        };
        // The pane shows 100 units across.
        let steps = rect(60, 0, 40, 10);
        assert!(!pane().holds_across(look(-10.), steps), "the right is cut");
        let moved = pane().centred_across(look(-10.), steps);
        assert!(close(moved.left, 30.) && close(moved.top, 7.), "{moved:?}");
        assert!(pane().holds_across(moved, steps));
        let wide = pane().centred_across(look(-10.), rect(60, 0, 400, 10));
        assert!(close(wide.left, 60.), "{wide:?}");
    }

    #[test]
    fn the_wheel_is_the_pictures_only_while_it_shows_more_of_the_picture() {
        // The pane shows 100 by 50 units. The picture is 60 wide and 120 tall.
        let picture = rect(0, 0, 60, 120);
        let top = FlowView {
            zoom: 1.,
            left: -2.,
            top: -2.,
        };
        let none = point(px(0.), px(0.));
        // At the top, a turn up shows nothing more, and a turn down does.
        assert_eq!(
            pane().wheel_shows_more(top, picture, 2., point(px(0.), px(30.))),
            none
        );
        let down = point(px(0.), px(-30.));
        assert_eq!(pane().wheel_shows_more(top, picture, 2., down), down);
        // All of it fits across, so a turn sideways is never the picture's.
        assert_eq!(
            pane().wheel_shows_more(top, picture, 2., point(px(-30.), px(0.))),
            none
        );
        assert_eq!(
            pane().wheel_shows_more(top, picture, 2., point(px(30.), px(0.))),
            none
        );
        // At the bottom it is the other way round.
        let bottom = FlowView { top: 72., ..top };
        assert_eq!(pane().wheel_shows_more(bottom, picture, 2., down), none);
        let up = point(px(0.), px(30.));
        assert_eq!(pane().wheel_shows_more(bottom, picture, 2., up), up);
        // A turn both ways keeps only the way that shows more.
        assert_eq!(
            pane().wheel_shows_more(top, picture, 2., point(px(-30.), px(-30.))),
            down
        );
    }

    #[test]
    fn grid_points_round_trip_through_any_pan_and_zoom() {
        let pane = pane();
        for view in [
            FlowView {
                zoom: 1.,
                left: 0.,
                top: 0.,
            },
            FlowView {
                zoom: 2.5,
                left: -14.,
                top: 60.,
            },
            FlowView {
                zoom: 0.2,
                left: 400.,
                top: -3.,
            },
        ] {
            for (x, y) in [(0., 0.), (12., 4.), (-250., 900.), (1000., 1000.)] {
                let screen = pane.to_screen(view, x, y);
                let (back_x, back_y) = pane.to_grid(view, screen);
                assert!(close(back_x, x) && close(back_y, y), "{x},{y} at {view:?}");
            }
        }
        let life = FlowView {
            zoom: 1.,
            left: 0.,
            top: 0.,
        };
        assert_eq!(
            pane.rect(life, rect(2, 3, 24, 8)),
            Bounds::new(point(px(120.), px(80.)), size(px(240.), px(80.)))
        );
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer_and_respects_limits() {
        let pane = pane();
        let anchor = point(px(300.), px(120.));
        let start = FlowView {
            zoom: 1.,
            left: 5.,
            top: 7.,
        };
        let under = pane.to_grid(start, anchor);
        let zoomed = pane.zoomed_about(start, anchor, 1.25, (0.2, 2.5));
        assert!(close(zoomed.zoom, 1.25));
        let after = pane.to_grid(zoomed, anchor);
        assert!(close(after.0, under.0) && close(after.1, under.1));
        let capped = pane.zoomed_about(zoomed, anchor, 100., (0.2, 2.5));
        assert!(close(capped.zoom, 2.5));
        let floor = pane.zoomed_about(capped, anchor, 0.0001, (0.2, 2.5));
        assert!(close(floor.zoom, 0.2));
        assert_eq!(
            pane.zoomed_about(start, anchor, f32::NAN, (0.2, 2.5)),
            start
        );
        assert_eq!(pane.zoomed_about(start, anchor, 0., (0.2, 2.5)), start);
    }

    #[test]
    fn fitting_shows_the_whole_picture_and_never_enlarges_it() {
        let pane = pane();
        // 100 by 50 units of pane at zoom 1.
        let small = rect(0, 0, 24, 20);
        let view = pane.fitted(small, small, rect(0, 0, 24, 8), 2., (0.2, 1.));
        assert!(close(view.zoom, 1.), "a small picture is not blown up");
        assert!(pane.holds(view, small));
        // In the middle across, at the top down.
        assert!(close(view.left, -38.));
        assert!(close(view.top, -2.));

        let large = rect(-40, 0, 400, 200);
        let view = pane.fitted(large, large, rect(148, 0, 24, 8), 2., (0.2, 1.));
        assert!(view.zoom < 1.);
        assert!(pane.holds(view, large), "{view:?}");

        // Too large for the smallest zoom: the first box is still in sight.
        let huge = rect(0, 0, 2000, 9000);
        let first = rect(988, 0, 24, 8);
        let view = pane.fitted(huge, huge, first, 2., (0.2, 1.));
        assert!(close(view.zoom, 0.2));
        assert!(pane.holds(view, first), "{view:?}");
    }

    #[test]
    fn fitting_puts_the_steps_in_the_middle_and_keeps_everything_in_sight() {
        let pane = pane();
        // 100 units of pane across. The steps take 24 of them and a lane to
        // their right takes the picture out to 56.
        let (picture, steps) = (rect(0, 0, 56, 20), rect(0, 0, 24, 20));
        let view = pane.fitted(picture, steps, rect(0, 0, 24, 8), 2., (0.2, 1.));
        assert!(pane.holds(view, picture), "{view:?}");
        // The middle of the steps (12) is the middle of the pane (left + 50).
        assert!(close(view.left, -38.), "{view:?}");

        // A picture nearly as wide as the pane: the steps go as near the
        // middle as the lane allows, and the lane stays in sight.
        let picture = rect(0, 0, 94, 20);
        let view = pane.fitted(picture, steps, rect(0, 0, 24, 8), 2., (0.2, 1.));
        assert!(pane.holds(view, picture), "{view:?}");
        assert!(close(view.left, -4.), "{view:?}");
    }

    #[test]
    fn revealing_moves_no_further_than_it_has_to() {
        let pane = pane();
        let view = FlowView {
            zoom: 1.,
            left: 0.,
            top: 0.,
        };
        let seen = rect(10, 10, 24, 8);
        assert_eq!(pane.revealing(view, seen, 2.), view);
        let below = rect(10, 60, 24, 8);
        let moved = pane.revealing(view, below, 2.);
        assert!(close(moved.left, 0.));
        assert!(close(moved.top, 20.), "{moved:?}");
        assert!(pane.holds(moved, below));
        let before = rect(-30, -20, 24, 8);
        let moved = pane.revealing(view, before, 2.);
        assert!(close(moved.left, -32.) && close(moved.top, -22.));
        // Larger than the pane: its top-left corner.
        let wide = rect(500, 500, 400, 8);
        let moved = pane.revealing(view, wide, 2.);
        assert!(close(moved.left, 498.));
    }

    #[test]
    fn the_picture_cannot_be_dragged_out_of_reach() {
        let pane = pane();
        let picture = rect(0, 0, 60, 80);
        let lost = FlowView {
            zoom: 1.,
            left: 5000.,
            top: -5000.,
        };
        let kept = pane.within_reach(lost, picture, 8.);
        assert!(pane.sees(kept, picture));
        assert!(close(kept.left, 52.) && close(kept.top, -42.), "{kept:?}");
        let fine = FlowView {
            zoom: 1.,
            left: -10.,
            top: 4.,
        };
        assert_eq!(pane.within_reach(fine, picture, 8.), fine);
    }

    #[test]
    fn only_what_reaches_the_pane_is_seen() {
        let pane = pane();
        let view = FlowView {
            zoom: 1.,
            left: 0.,
            top: 0.,
        };
        assert!(pane.sees(view, rect(90, 40, 24, 8)));
        assert!(!pane.holds(view, rect(90, 40, 24, 8)));
        assert!(!pane.sees(view, rect(101, 0, 24, 8)));
        assert!(!pane.sees(view, rect(0, -20, 24, 8)));
        // A line straight down has no width and is still seen.
        assert!(pane.sees(
            view,
            around(&[FlowPoint { x: 12, y: -5 }, FlowPoint { x: 12, y: 5 }])
        ));
    }

    #[test]
    fn saved_places_are_even() {
        assert_eq!(even(3.2), 4);
        assert_eq!(even(2.9), 2);
        assert_eq!(even(-5.1), -6);
        assert_eq!(even(0.4), 0);
        assert_eq!(whole(7.5), 8);
        assert_eq!(whole(f32::MAX), 1_000_000);
    }
}
