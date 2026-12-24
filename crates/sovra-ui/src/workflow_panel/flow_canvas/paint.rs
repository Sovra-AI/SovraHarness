//! What the picture paints itself: the dots behind it, the lines with their
//! arrowheads, the joins, and the lane with its dotted lines. Boxes and words
//! are elements laid over this. Only what reaches the pane is painted.

use std::rc::Rc;

use gpui_kit::{Bounds, Hsla, PathBuilder, Pixels, Point, Window, fill, point, size};
use sovra_core::workflows::{FlowPoint, FlowScene, LineEnd};

use super::scene_index::SceneIndex;
use super::viewport::{FlowView, Pane, units};

/// Everything one frame of painting needs, gathered while the view renders.
pub(super) struct PaintJob {
    pub(super) scene: Rc<FlowScene>,
    pub(super) index: Rc<SceneIndex>,
    /// `None` until the pane has been measured once.
    pub(super) view: Option<FlowView>,
    /// One grid unit at zoom 1.
    pub(super) unit: Pixels,
    pub(super) line: Pixels,
    /// One dot and one space of a dotted line, at zoom 1.
    pub(super) dash: Pixels,
    /// The length of an arrowhead at zoom 1.
    pub(super) arrow: Pixels,
    /// The width of a join at zoom 1.
    pub(super) join: Pixels,
    pub(super) grid_step: Pixels,
    pub(super) grid_min_step: Pixels,
    pub(super) lane_radius: Pixels,
    pub(super) ink: Hsla,
    pub(super) grid: Hsla,
    pub(super) lane: Hsla,
}

pub(super) fn picture(bounds: Bounds<Pixels>, job: &PaintJob, window: &mut Window) {
    let Some(view) = job.view else {
        return;
    };
    let pane = Pane {
        bounds,
        unit: job.unit,
    };
    dots(pane, view, job, window);
    let scene = job.scene.as_ref();
    if let Some(lane) = &scene.undo_lane
        && pane.sees(view, lane.rect)
    {
        window.paint_quad(fill(pane.rect(view, lane.rect), job.lane).corner_radii(job.lane_radius));
    }
    let on_screen = |points: &[FlowPoint]| -> Vec<Point<Pixels>> {
        points
            .iter()
            .map(|at| pane.to_screen(view, units(at.x), units(at.y)))
            .collect()
    };
    for (line, room) in scene.lines.iter().zip(&job.index.line_bounds) {
        if !pane.sees(view, *room) {
            continue;
        }
        let points = on_screen(&line.points);
        // A line into a box ends in an arrowhead. One into a join just meets it.
        let head = match line.to {
            LineEnd::Box(_) => job.arrow * view.zoom,
            LineEnd::Join(_) => Pixels::ZERO,
        };
        run(&points, head, job.line, None, job.ink, window);
    }
    // The line into the gap after the last step ends at no box, so it has no
    // arrowhead: it stops where that gap's way to add a step is drawn.
    if scene.tail.points.len() > 1 && pane.sees(view, job.index.tail_bounds) {
        run(
            &on_screen(&scene.tail.points),
            Pixels::ZERO,
            job.line,
            None,
            job.ink,
            window,
        );
    }
    let across = job.join * view.zoom;
    for join in &scene.joins {
        let centre = pane.to_screen(view, units(join.at.x), units(join.at.y));
        let spot = Bounds::new(
            point(centre.x - across / 2., centre.y - across / 2.),
            size(across, across),
        );
        if spot.intersects(&bounds) {
            window.paint_quad(fill(spot, job.ink).corner_radii(across / 2.));
        }
    }
    if let Some(lane) = &scene.undo_lane {
        let dash = (job.dash * view.zoom).max(job.line);
        for (item, room) in lane.items.iter().zip(&job.index.undo_bounds) {
            if pane.sees(view, *room) {
                run(
                    &on_screen(&item.line),
                    Pixels::ZERO,
                    job.line,
                    Some(dash),
                    job.ink,
                    window,
                );
            }
        }
    }
}

/// One line through `points`, every corner a right angle because the layout
/// made it so, with an arrowhead `head` long at its end when `head` is not zero.
fn run(
    points: &[Point<Pixels>],
    head: Pixels,
    width: Pixels,
    dash: Option<Pixels>,
    ink: Hsla,
    window: &mut Window,
) {
    let [rest @ .., before, end] = points else {
        return;
    };
    let (before, end) = (*before, *end);
    let across = f32::from(end.x - before.x);
    let down = f32::from(end.y - before.y);
    let length = across.hypot(down);
    // The line stops at the back of the arrowhead, so its square end does not
    // show past the point.
    let (stop, arrow) = if head > Pixels::ZERO && length > 0. {
        let (along_x, along_y) = (across / length, down / length);
        // Never longer than the piece of line it sits on.
        let reach = head * (length / f32::from(head)).min(1.);
        let back = point(end.x - reach * along_x, end.y - reach * along_y);
        let half = reach * 0.5;
        (
            back,
            Some([
                end,
                point(back.x - half * along_y, back.y + half * along_x),
                point(back.x + half * along_y, back.y - half * along_x),
            ]),
        )
    } else {
        (end, None)
    };
    let mut path = PathBuilder::stroke(width);
    if let Some(dash) = dash {
        path = path.dash_array(&[dash, dash]);
    }
    let mut corners = rest.iter().copied().chain([before, stop]);
    if let Some(first) = corners.next() {
        path.move_to(first);
        for corner in corners {
            path.line_to(corner);
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, ink);
        }
    }
    if let Some([tip, left, right]) = arrow {
        let mut path = PathBuilder::fill();
        path.move_to(tip);
        path.line_to(left);
        path.line_to(right);
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, ink);
        }
    }
}

/// A quiet dot grid that moves with the picture, so panning and zooming read
/// as motion. The dots thin out as the picture shrinks, so a zoomed-out pane
/// never paints many more of them.
fn dots(pane: Pane, view: FlowView, job: &PaintJob, window: &mut Window) {
    let mut step = job.grid_step * view.zoom;
    if step <= Pixels::ZERO || job.grid_min_step <= Pixels::ZERO {
        return;
    }
    while step < job.grid_min_step {
        step *= 2.;
    }
    let dot = job.line;
    let bounds = pane.bounds;
    let origin = pane.to_screen(view, 0., 0.);
    let first = |origin: Pixels, start: Pixels| {
        let offset = (origin - start) % step;
        start
            + if offset < Pixels::ZERO {
                offset + step
            } else {
                offset
            }
    };
    let mut y = first(origin.y, bounds.origin.y);
    while y < bounds.bottom() {
        let mut x = first(origin.x, bounds.origin.x);
        while x < bounds.right() {
            window.paint_quad(
                fill(Bounds::new(point(x, y), size(dot, dot)), job.grid).corner_radii(dot * 0.5),
            );
            x += step;
        }
        y += step;
    }
}
