//! Something that opens at the thing that was pressed, over what is around it:
//! under it where there is room, over it where there is not, and always whole
//! inside the pane it belongs to.
//!
//! GPUI's own anchored element keeps to the window. A pane beside the chat has
//! to keep to itself, and what was pressed moves when its list is scrolled, so
//! this one is told both places ([`Spot`]) as they are drawn in the same frame.

use std::cell::Cell;
use std::panic::Location;
use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, Bounds, Display, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, ParentElement as _, Pixels, Point, Position, Size, Style, Styled as _,
    Window, canvas, deferred, div, point,
};

/// Where something was last drawn. Shared between what is pressed and what
/// opens there.
#[derive(Debug, Clone, Default)]
pub struct Spot(Rc<Cell<Option<Bounds<Pixels>>>>);

impl Spot {
    /// Where it is, when it has been drawn.
    #[must_use]
    pub fn get(&self) -> Option<Bounds<Pixels>> {
        self.0.get()
    }

    /// Nothing is drawn there any more.
    pub fn forget(&self) {
        self.0.set(None);
    }

    /// Notes where the element this is placed in is drawn. Place it as a child
    /// of what is `relative()`.
    pub fn probe(&self) -> impl IntoElement + use<> {
        let spot = self.clone();
        canvas(move |drawn, _, _| spot.0.set(Some(drawn)), |_, (), _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full()
    }
}

/// How a popup lies against what opened it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupSide {
    /// Its middle under the middle of what was pressed.
    Middle,
    /// Its right edge under the right edge of what was pressed.
    Right,
}

/// Opens `content` at `spot`, inside `pane`. `gap` is what is kept free
/// between the two, and `margin` between the popup and the edge of the pane.
/// It is drawn over everything, so it takes no room where it is placed.
pub fn popup(
    spot: &Spot,
    pane: &Spot,
    side: PopupSide,
    gap: Pixels,
    margin: Pixels,
    content: impl IntoElement,
) -> impl IntoElement {
    // Laid out in the pane's own corner, so what it takes of the pane is known;
    // it moves from there to where it opens.
    deferred(Popup {
        spot: spot.clone(),
        pane: pane.clone(),
        side,
        gap,
        margin,
        content: div()
            .flex_none()
            .child(content.into_any_element())
            .into_any_element(),
    })
    .with_priority(1)
}

struct Popup {
    spot: Spot,
    pane: Spot,
    side: PopupSide,
    gap: Pixels,
    margin: Pixels,
    content: AnyElement,
}

/// Where a popup of `size` goes: its top left corner.
fn place(
    pressed: Bounds<Pixels>,
    pane: Bounds<Pixels>,
    size: Size<Pixels>,
    side: PopupSide,
    gap: Pixels,
    margin: Pixels,
) -> Point<Pixels> {
    let left = match side {
        PopupSide::Middle => pressed.center().x - size.width / 2.,
        PopupSide::Right => pressed.right() - size.width,
    };
    // Where the pane is too narrow or too low for both margins, the start of
    // the popup is what stays in sight.
    let left = left
        .min(pane.right() - margin - size.width)
        .max(pane.left() + margin.min((pane.size.width - size.width).max(Pixels::ZERO) / 2.));
    let under = pressed.bottom() + gap;
    let over = pressed.top() - gap - size.height;
    let last = pane.bottom() - margin - size.height;
    let first = pane.top() + margin;
    let top = if under <= last {
        under
    } else if over >= first {
        over
    } else {
        // Neither side has room for all of it: it covers what was pressed,
        // which it says in its own words.
        last.max(first)
    };
    point(left, top.max(first))
}

impl IntoElement for Popup {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Popup {
    type RequestLayoutState = LayoutId;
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
    ) -> (LayoutId, LayoutId) {
        let content = self.content.request_layout(window, cx);
        let style = Style {
            position: Position::Absolute,
            display: Display::Flex,
            ..Style::default()
        };
        (window.request_layout(style, [content], cx), content)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        content: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let size = window.layout_bounds(*content).size;
        let pane = self.pane.get().unwrap_or(bounds);
        // What was pressed can be scrolled out of its list, or not be drawn
        // yet: the popup then opens in the middle of the top.
        let pressed = self.spot.get().unwrap_or_else(|| Bounds {
            origin: point(pane.center().x, pane.top()),
            size: Size::default(),
        });
        let at = place(pressed, pane, size, self.side, self.gap, self.margin);
        let moved = at - bounds.origin;
        let moved = point(moved.x.round(), moved.y.round());
        window.with_element_offset(moved, |window| {
            self.content.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.content.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{px, size};

    use super::*;

    fn at(x: f32, y: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(24.), px(24.)),
        }
    }

    fn placed(pressed: Bounds<Pixels>, pane: Bounds<Pixels>, of: Size<Pixels>) -> Bounds<Pixels> {
        let origin = place(pressed, pane, of, PopupSide::Middle, px(12.), px(12.));
        Bounds { origin, size: of }
    }

    #[test]
    fn a_popup_opens_under_what_was_pressed_over_it_or_inside_the_pane() {
        let pane = Bounds {
            origin: point(px(800.), px(60.)),
            size: size(px(680.), px(860.)),
        };
        let list = size(px(372.), px(414.));
        // Under it, in its middle.
        let under = placed(at(1_000., 200.), pane, list);
        assert_eq!(under.top(), px(236.));
        assert_eq!(under.center().x, px(1_012.));
        // Over it where there is no room under it.
        let over = placed(at(1_000., 800.), pane, list);
        assert_eq!(over.bottom(), px(788.));
        // Beside the edge it keeps to the pane.
        assert_eq!(placed(at(802., 200.), pane, list).left(), px(812.));
        assert_eq!(placed(at(1_450., 200.), pane, list).right(), px(1_468.));
        // Its right edge under the right edge.
        let menu = place(
            at(1_400., 80.),
            pane,
            size(px(262.), px(300.)),
            PopupSide::Right,
            px(4.),
            px(12.),
        );
        assert_eq!(menu.x, px(1_424. - 262.));
    }

    #[test]
    fn a_popup_is_whole_in_a_pane_with_no_room_on_either_side() {
        // The least window: neither over nor under has room.
        let pane = Bounds {
            origin: point(px(0.), px(100.)),
            size: size(px(400.), px(320.)),
        };
        let list = size(px(372.), px(296.));
        for y in [110., 200., 300., 390.] {
            let shown = placed(at(20., y), pane, list);
            assert!(shown.top() >= pane.top() && shown.bottom() <= pane.bottom());
            assert!(shown.left() >= pane.left() && shown.right() <= pane.right());
        }
        // One that is larger than the pane shows its start.
        let huge = placed(at(20., 200.), pane, size(px(500.), px(900.)));
        assert_eq!(huge.top(), px(112.));
        assert!(huge.left() <= px(12.) && huge.left() >= px(0.));
    }
}
