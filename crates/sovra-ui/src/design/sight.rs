//! What of an element is in sight inside the areas that scroll around it, and
//! moving such an area without a mouse.
//!
//! The Tab key goes to controls that are out of sight as well. GPUI has a way
//! to bring them back: what has the keyboard asks for its place to be shown
//! ([`Window::request_autoscroll`]), and what scrolls around it answers
//! ([`Window::take_autoscroll`]). Its text boxes ask and its `List` answers.
//! Here are the two halves it leaves to the app: [`in_sight`] and
//! [`group_in_sight`] ask, [`follows_keyboard`] and [`row_follows_keyboard`] answer.

use std::cell::Cell;
use std::mem;
use std::panic::Location;
use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, Entity, FocusHandle, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, ListAlignment, ListOffset,
    ListState, Pixels, ScrollHandle, StatefulInteractiveElement, Styled as _, Window, canvas,
    point, px,
};

use super::tokens;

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
    /// Whether there is anything to see it in at all.
    pub(crate) fn anything_shows(self) -> bool {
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

/// Moves what is in a scrolling area by `down`, never past either end. Says
/// how far it went.
pub fn scroll_by(scroll: &ScrollHandle, down: Pixels) -> Pixels {
    let offset = scroll.offset();
    let top = (offset.y + down)
        .min(Pixels::ZERO)
        .max(-scroll.max_offset().y);
    scroll.set_offset(point(offset.x, top));
    top - offset.y
}

/// Lets a scrolling area follow the keyboard, and scrolls it by `scroll`. Use it
/// as the last word on the area:
/// `div().id(..).overflow_y_scroll().child(..).map(|area| design::follows_keyboard(&self.scroll, area))`.
///
/// It moves only when the keyboard has just come to something that is not
/// wholly in sight, by as little as shows it, and at once, so there is nothing
/// to hold back for a person who asked for less motion. A click moves nothing:
/// it would take the control away from under the pointer. Areas may lie in
/// each other: each one shows what it can and asks the one around it.
#[must_use]
pub fn follows_keyboard<E>(scroll: &ScrollHandle, area: E) -> impl IntoElement + use<E>
where
    E: StatefulInteractiveElement + IntoElement,
{
    FollowsKeyboard {
        scroll: Some(scroll.clone()),
        area: area.track_scroll(scroll).into_any_element(),
    }
}

/// For a short list that scrolls inside a page that scrolls. It follows the keyboard, and
/// the wheel moves the list for as long as there is more of it that way, and then the page.
/// GPUI alone moves both at once, so that what is read runs away twice as fast.
#[must_use]
pub fn scrolls_before_its_page<E>(scroll: &ScrollHandle, area: E) -> impl IntoElement + use<E>
where
    E: StatefulInteractiveElement + IntoElement,
{
    let list = scroll.clone();
    let area = area.on_scroll(move |event, window, cx| {
        let by = event.delta.pixel_delta(window.line_height()).y;
        if moved_by(by, list.offset().y, list.max_offset().y) {
            cx.stop_propagation();
        }
    });
    follows_keyboard(scroll, area)
}

/// Whether a list that is at `now` got there because the wheel turned `by`. GPUI has added
/// that already, even past an end of the list, which the next frame puts right. `most` is
/// how far the list goes: one that shows all it has never takes the wheel from its page,
/// also when it is not made to scroll at the moment and GPUI added nothing.
fn moved_by(by: Pixels, now: Pixels, most: Pixels) -> bool {
    let before = now - by;
    if most <= SLACK {
        false
    } else if by < Pixels::ZERO {
        before > SLACK - most
    } else {
        by > Pixels::ZERO && before < -SLACK
    }
}

/// For a GPUI `List` in an area that scrolls. The list follows the keyboard by
/// itself, and forgets what was asked for beside it: this keeps it for the
/// area around the list.
#[must_use]
pub fn list_beside_others<E: IntoElement>(list: E) -> impl IntoElement + use<E> {
    FollowsKeyboard {
        scroll: None,
        area: list.into_any_element(),
    }
}

/// What a GPUI `List` of `count` rows keeps, read from the top. Every list is made with this.
///
/// A list measures only the rows it draws, and the wheel cannot go past what is measured. With
/// nothing measured beyond its edges it stops for good where a row ends right at an edge: at
/// the first row in sight on the way up, whatever lies above it.
#[must_use]
pub fn list_state(count: usize, window: &Window, cx: &App) -> ListState {
    let beyond = tokens(cx).layout.list_measured_beyond;
    ListState::new(
        count,
        ListAlignment::Top,
        beyond.to_pixels(window.rem_size()),
    )
}

/// How much of a GPUI `List` something that lies over its lower edge takes away, such as
/// the button that goes to the latest message.
#[derive(Debug, Clone, Default)]
pub struct Covered(Rc<Cell<Pixels>>);

impl Covered {
    /// Notes where what lies over the `list` begins. Place it as a child of that, which is
    /// `relative()` or `absolute()`.
    pub fn probe(&self, list: &ListState) -> impl IntoElement + use<> {
        let (covered, list) = (self.clone(), list.clone());
        sight_probe(move |sight, _, _| {
            let below = list.viewport_bounds().bottom() - sight.drawn.top();
            covered.0.set(below.max(Pixels::ZERO));
        })
    }
}

/// Lets a GPUI `List` follow the keyboard to what is in its row `index`. Place it as the last
/// child of each row, which is `relative()`.
///
/// The list has a way of its own, which knows nothing of what lies over it, and goes back to
/// its end at once while it keeps to that. This one keeps clear of what has `covered` it, as
/// long as what has the keyboard fits beside that.
pub fn row_follows_keyboard(
    list: &ListState,
    index: usize,
    covered: &Covered,
) -> impl IntoElement + use<> {
    let (list, covered) = (list.clone(), covered.clone());
    canvas(
        move |row, window, cx| {
            let Some(asked) = window.take_autoscroll() else {
                return;
            };
            // As in every other area: a click moves nothing.
            if !window.last_input_was_keyboard() {
                return;
            }
            let from_top = asked.top() - row.top();
            // The list is in the middle of its own layout.
            window.defer(cx, move |window, _| {
                if show_in_row(&list, index, from_top, asked, covered.0.get()) {
                    window.refresh();
                }
            });
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Scrolls the `list` by as little as shows `asked`, which begins `from_top` below the top of
/// row `index`. Says whether it had to.
fn show_in_row(
    list: &ListState,
    index: usize,
    from_top: Pixels,
    asked: Bounds<Pixels>,
    covered: Pixels,
) -> bool {
    let mut open = list.viewport_bounds();
    let tall = asked.size.height;
    // Nothing lies over a list that keeps to its end.
    if !list.is_following_tail() && tall + covered <= open.size.height {
        open.size.height -= covered;
    }
    // A row far away is drawn as well while it has the keyboard, but not where it belongs.
    // The list knows no place for it, and what is asked for goes to the top.
    let lower = match list.bounds_for_item(index) {
        Some(row) => {
            let drawn = Bounds::new(point(asked.left(), row.top() + from_top), asked.size);
            let sight = Sight { drawn, open };
            let moved = sight.into_view();
            if moved == Pixels::ZERO {
                return false;
            }
            drawn.top() + moved - open.top()
        }
        None => Pixels::ZERO,
    };
    list.scroll_to(ListOffset {
        item_ix: index,
        offset_in_item: from_top.max(Pixels::ZERO),
    });
    list.scroll_by(from_top.min(Pixels::ZERO) - lower);
    true
}

/// See [`follows_keyboard`] and [`list_beside_others`]. It is laid out as what
/// it holds.
struct FollowsKeyboard {
    scroll: Option<ScrollHandle>,
    area: AnyElement,
}

impl IntoElement for FollowsKeyboard {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for FollowsKeyboard {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.area.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        // What something beside the area asked for is not for the area.
        let beside = window.take_autoscroll();
        self.area.prepaint(window, cx);
        let asked = match (window.take_autoscroll(), &self.scroll) {
            (Some(_), Some(_)) if !window.last_input_was_keyboard() => None,
            (Some(asked), Some(scroll)) => {
                let sight = Sight {
                    drawn: asked,
                    open: scroll.bounds(),
                };
                let moved = scroll_by(scroll, sight.into_view());
                if moved != Pixels::ZERO {
                    // What the area holds was placed already, so it moves in the
                    // next frame, and nothing else asks for one.
                    window.on_next_frame(|window, _| window.refresh());
                }
                Some(Bounds {
                    origin: asked.origin + point(Pixels::ZERO, moved),
                    size: asked.size,
                })
            }
            (asked, _) => asked,
        };
        if let Some(asked) = asked.or(beside) {
            window.request_autoscroll(asked);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.area.paint(window, cx);
    }
}

/// Keeps the words over a field in sight together with it. Place it as the
/// last child of the block that holds both. Where there is no room for both,
/// what has the keyboard wins.
pub fn label_in_sight() -> impl IntoElement {
    canvas(
        |block, window, _| {
            let Some(asked) = window.take_autoscroll() else {
                return;
            };
            let room = window.content_mask().bounds.size.height;
            window.request_autoscroll(with_its_label(asked, block, room));
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// `asked`, from the top of the `block` it lies in when that fits in `room`.
fn with_its_label(asked: Bounds<Pixels>, block: Bounds<Pixels>, room: Pixels) -> Bounds<Pixels> {
    let top = asked.top().min(block.top());
    let tall = asked.bottom() - top;
    if !block.contains(&asked.center()) || tall > room {
        return asked;
    }
    Bounds::from_corners(point(asked.left(), top), asked.bottom_right())
}

/// A button that asks to be in sight when the keyboard comes to it. Use it as
/// the last word on the button: `design::button(..).on_click(..).map(design::in_sight)`.
#[must_use]
pub fn in_sight(mut button: Button) -> impl IntoElement + use<> {
    let id = button.interactivity().element_id.clone();
    AsksForSight::new(id, move |focus| {
        button.track_focus(focus).into_any_element()
    })
}

/// The same for whatever holds something else that takes the keyboard, such
/// as a switch: the whole of it is asked for. It needs an id, and must not
/// have a focus handle of its own.
#[must_use]
pub fn group_in_sight<E>(mut group: E) -> impl IntoElement + use<E>
where
    E: InteractiveElement + IntoElement + 'static,
{
    let id = group.interactivity().element_id.clone();
    AsksForSight::new(id, move |focus| group.track_focus(focus).into_any_element())
}

/// For what has the keyboard as a whole and moves a mark of its own with the
/// arrow keys, such as the boxes of a picture: asks for the place of that
/// `mark` each time the keyboard comes to it. `mark` is `None` while the
/// keyboard is elsewhere. `place` is told where the element this lies in was
/// drawn. Put it in as the last child.
pub fn mark_in_sight(
    id: impl Into<ElementId>,
    mark: Option<usize>,
    place: impl FnOnce(Bounds<Pixels>, &App) -> Option<Bounds<Pixels>> + 'static,
) -> impl IntoElement {
    let id = id.into();
    canvas(
        move |drawn, window, cx| {
            let shown = window.use_keyed_state(id, cx, |_, _| None::<usize>);
            if *shown.read(cx) == mark {
                return;
            }
            // What has no place yet is asked for once it has one.
            let place = mark.and_then(|_| place(drawn, cx));
            if mark.is_some() && place.is_none() {
                return;
            }
            shown.update(cx, |shown, _| *shown = mark);
            if let Some(place) = place
                && window.last_input_was_keyboard()
            {
                window.request_autoscroll(place);
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Draws the control with the focus handle that is watched for it.
type Draw = Box<dyn FnOnce(&FocusHandle) -> AnyElement>;

/// See [`in_sight`] and [`group_in_sight`]. It takes no room of its own: it is
/// laid out as what it holds.
struct AsksForSight {
    id: ElementId,
    draw: Option<Draw>,
}

/// What is kept of a control from one frame to the next.
struct Kept {
    focus: FocusHandle,
    had_keyboard: bool,
}

impl AsksForSight {
    fn new(id: Option<ElementId>, draw: impl FnOnce(&FocusHandle) -> AnyElement + 'static) -> Self {
        Self {
            id: id.unwrap_or_else(|| ElementId::Name("in-sight".into())),
            draw: Some(Box::new(draw)),
        }
    }
}

impl IntoElement for AsksForSight {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for AsksForSight {
    type RequestLayoutState = (AnyElement, Entity<Kept>);
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let kept = window.use_keyed_state(self.id.clone(), cx, |_, cx| Kept {
            focus: cx.focus_handle(),
            had_keyboard: false,
        });
        let draw = self
            .draw
            .take()
            .expect("GPUI lays an element out once, and makes it anew for each frame");
        let mut held = draw(&kept.read(cx).focus);
        (held.request_layout(window, cx), (held, kept))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (held, kept): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        held.prepaint(window, cx);
        let nearer = window.take_autoscroll();
        let has = kept.read(cx).focus.contains_focused(window, cx);
        let had = kept.update(cx, |kept, _| mem::replace(&mut kept.had_keyboard, has));
        // Something inside that asks for itself knows its place better.
        if let Some(asked) = nearer {
            window.request_autoscroll(asked);
        } else if has && !had && window.last_input_was_keyboard() {
            // The ring around it is to be seen as well.
            let ring = tokens(cx).space.compact.to_pixels(window.rem_size());
            window.request_autoscroll(bounds.dilate(ring));
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (held, _): &mut Self::RequestLayoutState,
        (): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        held.paint(window, cx);
    }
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
    fn a_list_has_the_wheel_until_it_is_at_its_end() {
        let moved = |by: f32, before: f32| moved_by(px(by), px(before + by), px(100.));
        assert!(moved(-20., 0.), "down from the top");
        assert!(
            moved(-20., -90.),
            "the last of it, though the wheel went further"
        );
        assert!(!moved(-20., -100.), "at the end the page has it");
        assert!(moved(20., -100.), "and back up");
        assert!(!moved(20., 0.));
        assert!(!moved(0., -50.), "a wheel that only goes sideways");
        // A list that fits never holds the page back.
        assert!(!moved_by(px(-20.), px(-20.), px(0.)));
        assert!(!moved_by(px(20.), px(20.), px(0.)));
        // And of one that does not scroll at all, which GPUI leaves where it is.
        assert!(!moved_by(px(-20.), px(0.), px(0.)));
        assert!(!moved_by(px(20.), px(0.), px(0.)));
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

    #[test]
    fn the_words_over_a_field_are_shown_with_it_when_both_fit() {
        let from =
            |y: f32, height: f32| Bounds::new(point(px(0.), px(y)), size(px(50.), px(height)));
        let block = from(100., 90.);
        let field = from(150., 30.);
        assert_eq!(with_its_label(field, block, px(200.)), from(100., 80.));
        assert_eq!(with_its_label(field, block, px(79.)), field, "no room");
        // The ring around the first thing in the block reaches out of it.
        assert_eq!(
            with_its_label(from(96., 30.), block, px(200.)),
            from(96., 30.)
        );
        // Somebody else asked.
        let other = from(300., 30.);
        assert_eq!(with_its_label(other, block, px(900.)), other);
    }
}
