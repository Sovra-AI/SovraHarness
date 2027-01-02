//! When the end of a log is followed and when the reader is left where they
//! read (`panes::follows`).

use super::follows;
use gpui_kit::Pixels;

/// A place in a log, in points: nothing at its start, less further down.
fn at(points: i32) -> Pixels {
    let size = Pixels::from(points.unsigned_abs());
    if points < 0 { -size } else { size }
}

/// Whether the end is followed after a frame that went from `last` to
/// `offset` in a log that goes `max` down, with a slack of 36.
fn after(follow: bool, offset: i32, last: i32, max: i32) -> bool {
    follows(follow, at(offset), at(last), at(max), at(36))
}

#[test]
fn a_small_move_up_lets_go_of_the_end() {
    // One notch of a wheel, or a few points of a trackpad: less than the
    // slack, and still the reader's own move.
    assert!(!after(true, -394, -400, 400));
    // Standing there on the next frame does not take the end up again.
    assert!(!after(false, -394, -394, 400));
    // Nor does a further move up.
    assert!(!after(false, -380, -394, 400));
}

#[test]
fn coming_back_to_the_end_follows_it_again() {
    // Down into the slack, or all the way.
    assert!(after(false, -390, -300, 400));
    assert!(after(false, -400, -300, 400));
    // Still far from it: left where they are.
    assert!(!after(false, -200, -100, 400));
}

#[test]
fn the_end_moving_is_not_the_reader() {
    // The log grew: the place is the same, the end is further down.
    assert!(after(true, -400, -400, 900));
    assert!(!after(false, -100, -100, 900));
    // The log got shorter, or its room taller: the place is moved up to
    // the new end, which is still the end.
    assert!(after(true, -250, -400, 250));
    // Nothing to scroll at all.
    assert!(after(true, 0, 0, 0));
}
