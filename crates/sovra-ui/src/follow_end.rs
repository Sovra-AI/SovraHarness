//! Keeps a scrolling log on its newest line while the reader is there.
//!
//! One rule for every log that grows at its end: only the reader's own
//! scrolling leaves the end or comes back to it. Text that arrives, a box that
//! gets taller a frame late, or a window that gets smaller moves the end away
//! without the reader having left it, so the view goes back to the end.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, InteractiveElement, Pixels, ScrollEvent, ScrollHandle, StatefulInteractiveElement, Window,
};

/// Whether a log is following its end, and what it last saw.
#[derive(Debug)]
pub(crate) struct FollowEnd {
    following: bool,
    /// The scroll position and the furthest it could go, at the last frame.
    seen: Option<(Pixels, Pixels)>,
}

impl Default for FollowEnd {
    fn default() -> Self {
        Self {
            following: true,
            seen: None,
        }
    }
}

impl FollowEnd {
    /// Starts at the end again: another conversation, or the reader's own message.
    pub(crate) fn rejoin(&mut self) {
        self.following = true;
        self.seen = None;
    }

    /// The reader turned the wheel. Turning it back leaves the end.
    pub(crate) fn wheel(&mut self, event: &ScrollEvent, window: &Window) {
        if event.delta.pixel_delta(window.line_height()).y > Pixels::ZERO {
            self.following = false;
        }
    }

    /// Call on every frame: goes to the end while the reader is following.
    pub(crate) fn settle(&mut self, scroll: &ScrollHandle, tolerance: Pixels) {
        let (offset, furthest) = (scroll.offset().y, scroll.max_offset().y);
        self.following = follows(self.following, self.seen, offset, furthest, tolerance);
        self.seen = Some((offset, furthest));
        if self.following {
            scroll.scroll_to_bottom();
        }
    }
}

/// A box inside a page that shows a log: a command's output, a terminal, a
/// short transcript. It stays on its newest line, and turning the wheel in it
/// moves the box and not the page around it.
#[derive(Clone, Debug, Default)]
pub(crate) struct EndScroll {
    scroll: ScrollHandle,
    end: Rc<RefCell<FollowEnd>>,
}

impl EndScroll {
    /// Makes `log` that box. Call on every frame it is drawn.
    pub(crate) fn attach<E>(&self, log: E, cx: &App) -> E
    where
        E: StatefulInteractiveElement + InteractiveElement,
    {
        // Within two lines of the end still counts as reading the end.
        let near = cx.theme().font_size * 2.;
        self.end.borrow_mut().settle(&self.scroll, near);
        let (scroll, end) = (self.scroll.clone(), self.end.clone());
        log.track_scroll(&self.scroll).on_scroll(
            move |event: &ScrollEvent, window: &mut Window, cx: &mut App| {
                end.borrow_mut().wheel(event, window);
                // While this box can still move that way, the page stays put.
                let turned = event.delta.pixel_delta(window.line_height()).y;
                let (offset, furthest) = (scroll.offset().y, scroll.max_offset().y);
                let moves = (turned > Pixels::ZERO && offset < Pixels::ZERO)
                    || (turned < Pixels::ZERO && offset > -furthest);
                if moves {
                    cx.stop_propagation();
                }
            },
        )
    }
}

/// One [`EndScroll`] for each log on a page, by a name that outlives a frame.
#[derive(Clone, Debug, Default)]
pub(crate) struct EndScrolls(Rc<RefCell<HashMap<String, EndScroll>>>);

impl EndScrolls {
    pub(crate) fn of(&self, name: &str) -> EndScroll {
        self.0
            .borrow_mut()
            .entry(name.to_owned())
            .or_default()
            .clone()
    }

    /// Forgets every log, when the page shows something else.
    pub(crate) fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

/// The rule, apart from the window. `offset` is zero at the top and
/// `-furthest` at the end.
fn follows(
    following: bool,
    seen: Option<(Pixels, Pixels)>,
    offset: Pixels,
    furthest: Pixels,
    tolerance: Pixels,
) -> bool {
    if !following {
        // Coming back to the very end is how a reader asks to follow again. A
        // place near it is not enough: they may have only just scrolled up.
        return offset <= -furthest;
    }
    let at_end = offset <= -(furthest - tolerance);
    // The same amount of text at another place: the reader moved it, with the
    // scroll bar or the keyboard. More text, or less room, is not their doing.
    let reader_moved = seen.is_some_and(|(was, could)| could == furthest && was != offset);
    at_end || !reader_moved
}

#[cfg(test)]
mod tests {
    use gpui_kit::px;

    use super::follows;

    const NEAR: gpui_kit::Pixels = px(36.);

    #[test]
    fn it_starts_at_the_end_and_stays_while_text_arrives() {
        assert!(follows(true, None, px(0.), px(0.), NEAR));
        // A reply grew by far more than the tolerance in one frame.
        assert!(follows(
            true,
            Some((px(-100.), px(100.))),
            px(-100.),
            px(900.),
            NEAR
        ));
        // Its height arrived a frame after its text.
        assert!(follows(
            true,
            Some((px(-900.), px(900.))),
            px(-900.),
            px(1400.),
            NEAR
        ));
    }

    #[test]
    fn less_room_is_not_the_reader_leaving() {
        // A strip opened above: the same text now has further to scroll.
        assert!(follows(
            true,
            Some((px(-500.), px(500.))),
            px(-500.),
            px(700.),
            NEAR
        ));
    }

    #[test]
    fn a_reader_who_moved_away_is_left_alone() {
        // The scroll bar was dragged up with nothing new arriving.
        assert!(!follows(
            true,
            Some((px(-500.), px(500.))),
            px(-200.),
            px(500.),
            NEAR
        ));
        // More text arrives; they are still reading further up.
        assert!(!follows(
            false,
            Some((px(-200.), px(500.))),
            px(-200.),
            px(900.),
            NEAR
        ));
    }

    #[test]
    fn coming_back_to_the_end_follows_again() {
        assert!(follows(
            false,
            Some((px(-200.), px(500.))),
            px(-500.),
            px(500.),
            NEAR
        ));
        // Just above the end is where someone who scrolled up a little is reading.
        assert!(!follows(
            false,
            Some((px(-500.), px(500.))),
            px(-480.),
            px(500.),
            NEAR
        ));
    }

    #[test]
    fn a_small_nudge_near_the_end_keeps_following() {
        assert!(follows(
            true,
            Some((px(-500.), px(500.))),
            px(-490.),
            px(500.),
            NEAR
        ));
    }
}
