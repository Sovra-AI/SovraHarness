//! Long lists inside a page that scrolls, of which only the rows near what is on
//! screen are drawn.
//!
//! A row that is far away is an empty box as tall as the row was, so nothing else on
//! the page moves. Everything is drawn in a frame that a paired phone, a testing tool or
//! a screen reader reads, because those are told the whole page (`docs/performance.md`,
//! "Other pages").

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher as _};
use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, IntoElement as _, ParentElement as _, Pixels,
    ScrollHandle, SharedString, Styled as _, Window, div,
};

/// How many rows a list begins with, before it knows how tall they are and what is in
/// sight. A list that has no more than these is always drawn whole.
const FIRST: usize = 24;

/// Rows above what is in sight that are drawn in one frame only to learn how tall they
/// are now that the page has another width. The others follow in the next frames, so
/// dragging the edge of the window stays smooth. How tall a row further down is matters
/// only once the page gets near it.
const LEARNED_AT_ONCE: usize = 8;

/// Rows that are drawn at both ends of a list and on both sides of the one the keyboard is
/// at, however far away they are, so that the Tab key finds the next one. Two, because a
/// heading between rows has nothing to stop at.
const FOR_THE_KEYBOARD: usize = 2;

/// What a list knows of its rows from one frame to the next.
#[derive(Clone, Default)]
pub(crate) struct NearRows(Rc<RefCell<Known>>);

#[derive(Default)]
struct Known {
    rows: HashMap<u64, Measured>,
    /// The font, text size and width the rows were measured with.
    font: SharedString,
    rem: Pixels,
    width: Pixels,
    /// Goes up whenever one of those changes: what was measured before is only a guess.
    shape: u64,
    /// A row as they usually are, for those that were not drawn yet.
    usual: Option<Measured>,
    /// From the top of what scrolls to the first row.
    lead: Pixels,
    /// The row the keyboard came to last.
    keyboard: Option<u64>,
}

#[derive(Clone, Copy)]
struct Measured {
    /// The room between this row and the one above it.
    above: Pixels,
    height: Pixels,
    shape: u64,
}

/// The page a list is on.
#[derive(Clone, Copy)]
pub(crate) struct Page<'a> {
    pub(crate) scroll: &'a ScrollHandle,
    /// A screen reader is connected. It is told only what is drawn.
    pub(crate) read_aloud: bool,
    /// A row that is drawn wherever it is, such as one with an open menu.
    pub(crate) stays: Option<u64>,
}

/// A row of this frame.
struct Slot {
    key: u64,
    drawn: bool,
    height: Pixels,
    /// It is above what is in sight, and its height is only a guess.
    to_learn: bool,
}

/// Names a row by `parts`: what it is, and everything its height depends on besides the
/// page.
pub(crate) fn row_key(parts: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

impl NearRows {
    /// The rows named by `keys`, below each other on `page`. `draw` makes the one at an
    /// index.
    pub(crate) fn list<V: 'static>(
        &self,
        keys: &[u64],
        page: Page<'_>,
        cx: &Context<V>,
        mut draw: impl FnMut(usize) -> AnyElement,
    ) -> Div {
        let slots = self.plan(keys, page, cx);
        let rows: Vec<_> = slots
            .iter()
            .enumerate()
            .map(|(index, slot)| {
                if slot.drawn {
                    draw(index)
                } else {
                    div()
                        .w_full()
                        .h(slot.height)
                        .flex_shrink_0()
                        .into_any_element()
                }
            })
            .collect();
        let (known, scroll, view) = (self.clone(), page.scroll.clone(), cx.weak_entity());
        v_flex()
            .on_children_prepainted(move |children, window, cx| {
                if known.learn(&slots, &children, &scroll, window) {
                    // This frame is being drawn, so it cannot be asked for one yet.
                    let view = view.clone();
                    window.defer(cx, move |_, cx| {
                        view.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            })
            .w_full()
            .min_w_0()
            .children(rows)
    }

    /// Which rows to draw, and how tall each one is as far as it is known.
    fn plan(&self, keys: &[u64], page: Page<'_>, cx: &App) -> Vec<Slot> {
        let mut known = self.0.borrow_mut();
        let known = &mut *known;
        let font = &cx.theme().font_family;
        if known.font != *font {
            known.font = font.clone();
            known.shape += 1;
        }
        if known.rows.len() > 2 * keys.len() + FIRST {
            let still: HashSet<_> = keys.iter().copied().collect();
            known.rows.retain(|key, _| still.contains(key));
        }
        let everything =
            keys.len() <= FIRST || page.read_aloud || crate::development_view::page_is_read(cx);
        // One page above and below is drawn as well, so an ordinary scroll and the Tab
        // key meet rows that are there.
        let tall = page.scroll.bounds().size.height;
        let top = -page.scroll.offset().y;
        let near = top - tall..top + tall + tall;
        // Nothing has a place yet in a list that was never drawn.
        let first_time = known.usual.is_none();
        let mut room = LEARNED_AT_ONCE;
        let keyboard = known
            .keyboard
            .and_then(|key| keys.iter().position(|other| *other == key));
        let mut at = known.lead;
        keys.iter()
            .enumerate()
            .map(|(index, key)| {
                let row = known.rows.get(key).copied();
                let sure = row.is_some_and(|row| row.shape == known.shape);
                let place = row.or(known.usual);
                let height = place.map_or(Pixels::ZERO, |row| row.height);
                let begins = at + place.map_or(Pixels::ZERO, |row| row.above);
                at = begins + height;
                let mut drawn = everything
                    || if first_time {
                        index < FIRST
                    } else {
                        begins <= near.end && at >= near.start
                    }
                    // What is above the list can be taller than a page, and Shift and Tab
                    // go from the top of the page to its last control.
                    || index < FOR_THE_KEYBOARD
                    || index + FOR_THE_KEYBOARD >= keys.len()
                    || keyboard.is_some_and(|at| at.abs_diff(index) <= FOR_THE_KEYBOARD)
                    || page.stays == Some(*key);
                let to_learn = !sure && !drawn && !first_time && at < near.start;
                if to_learn && room > 0 {
                    room -= 1;
                    drawn = true;
                }
                Slot {
                    key: *key,
                    drawn,
                    height,
                    to_learn,
                }
            })
            .collect()
    }

    /// Takes the measure of the rows that were just laid out. True when another frame is
    /// needed: a row that was left out is in sight after all, or the height of some above
    /// it is still a guess.
    fn learn(
        &self,
        slots: &[Slot],
        children: &[Bounds<Pixels>],
        scroll: &ScrollHandle,
        window: &mut Window,
    ) -> bool {
        let mut known = self.0.borrow_mut();
        let known = &mut *known;
        let Some(first) = children.first() else {
            return false;
        };
        let mut again = false;
        let (width, rem) = (first.size.width, window.rem_size());
        if (width, rem) != (known.width, known.rem) {
            (known.width, known.rem) = (width, rem);
            known.shape += 1;
            again = slots.iter().any(|slot| !slot.drawn);
        }
        known.lead = first.top() - scroll.bounds().top() - scroll.offset().y;
        // The list only listens: what scrolls around it answers.
        let asked = window.take_autoscroll();
        if let Some(asked) = asked {
            window.request_autoscroll(asked);
        }
        let open = window.content_mask().bounds;
        let (mut above, mut drawn) = (first.top(), 0_f32);
        let mut together = (Pixels::ZERO, Pixels::ZERO);
        for (slot, bounds) in slots.iter().zip(children) {
            if slot.drawn {
                let row = Measured {
                    above: bounds.top() - above,
                    height: bounds.size.height,
                    shape: known.shape,
                };
                known.rows.insert(slot.key, row);
                drawn += 1.;
                together = (together.0 + row.above, together.1 + row.height);
            } else {
                let in_sight = bounds.top() < open.bottom() && bounds.bottom() > open.top();
                again |= slot.to_learn || in_sight;
                #[cfg(test)]
                if in_sight {
                    crate::page_costs::built("blank");
                }
            }
            if asked.is_some_and(|asked| bounds.contains(&asked.center())) {
                known.keyboard = Some(slot.key);
            }
            above = bounds.bottom();
        }
        if drawn > 0. {
            known.usual = Some(Measured {
                above: together.0 / drawn,
                height: together.1 / drawn,
                shape: known.shape,
            });
        }
        again
    }
}
