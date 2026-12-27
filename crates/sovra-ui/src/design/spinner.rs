//! The turning "working on it" icon.
//!
//! `IconName::LoaderCircle` means "busy" everywhere in Sovra. Drawn still it reads as
//! frozen, so it always turns. GPUI shows one still frame when the person asks for
//! reduced motion, so no reduced-motion branch is needed here.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::button::Button;
use gpui_kit::{
    AnyElement, App, Context, Div, EntityId, IntoElement, Pixels, RenderOnce, Styled as _,
    Transformation, Window, percentage,
};

use super::moments;

/// One full turn.
const TURN: Duration = Duration::from_millis(960);
/// The turn goes in steps, as the busy signs of the operating systems do. Each step
/// builds the page around the icon again, so there are no more than the eye needs.
const STEPS: u32 = 12;

/// Redraws `view` with the next step of the turning icons, about twelve times a second.
/// For news that keeps arriving on a page where something turns anyway.
pub(crate) fn redraw_with_spinners(view: EntityId, cx: &mut App) {
    moments::redraw_at_next(view, TURN / STEPS, cx);
}

/// A loader icon that turns. Style the icon (size, colour) before passing it in.
pub fn spinner(icon: Icon) -> AnyElement {
    Turning { icon }.into_any_element()
}

#[derive(IntoElement)]
struct Turning {
    icon: Icon,
}

impl RenderOnce for Turning {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        turned(self.icon, window.current_view(), cx)
    }
}

/// `thing`, which slides `way` to the right and back once in every `pass`. It moves when
/// the turning icons do: a page with both is built no more often than a page with one of
/// them. Nothing moves for a person who asked for reduced motion.
pub(crate) fn sliding(thing: Div, way: Pixels, pass: Duration) -> impl IntoElement {
    Sliding { thing, way, pass }
}

#[derive(IntoElement)]
struct Sliding {
    thing: Div,
    way: Pixels,
    pass: Duration,
}

impl RenderOnce for Sliding {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let steps = self.pass.div_duration_f32(TURN / STEPS).round();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a pass takes a second or two, so its steps are few"
        )]
        let step = moments::step(window.current_view(), self.pass, steps as u32, cx);
        #[expect(clippy::cast_precision_loss, reason = "one of a few steps")]
        let gone = step as f32 / steps.max(1.);
        // There and back, so it never jumps.
        self.thing.left(self.way * (1. - (2. * gone - 1.).abs()))
    }
}

/// `icon` as far round as every other turning icon; `view` is redrawn for the next step.
fn turned(icon: Icon, view: EntityId, cx: &mut App) -> Icon {
    let step = moments::step(view, TURN, STEPS, cx);
    #[expect(clippy::cast_precision_loss, reason = "a step is below twelve")]
    let turn = step as f32 / STEPS as f32;
    icon.transform(Transformation::rotate(percentage(turn)))
}

/// A status icon: the busy loader turns, every other icon stays still.
pub fn status_icon(name: IconName, style: impl FnOnce(Icon) -> Icon) -> AnyElement {
    let busy = is_busy(name);
    let icon = style(Icon::new(name));
    if busy {
        spinner(icon)
    } else {
        icon.into_any_element()
    }
}

/// Gives a button its icon, turning the busy loader. Unlike `Button::loading`, the
/// button stays pressable, for buttons that still do something while work runs. `cx`
/// is the view that draws the button.
pub fn with_status_icon<V: 'static>(button: Button, name: IconName, cx: &mut Context<V>) -> Button {
    if is_busy(name) {
        let view = cx.entity_id();
        button.icon(turned(Icon::new(name), view, cx))
    } else {
        button.icon(name)
    }
}

fn is_busy(name: IconName) -> bool {
    matches!(name, IconName::LoaderCircle)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::{Context, ParentElement as _, Render, TestAppContext, Window, div, px, size};

    use super::*;

    struct Host {
        icon: IconName,
        icons: usize,
        renders: Rc<Cell<usize>>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.renders.set(self.renders.get() + 1);
            div().children((0..self.icons).map(|_| status_icon(self.icon, |icon| icon)))
        }
    }

    /// Renders the icon, lets 300ms pass, and counts how often it was drawn.
    fn renders_over_time(icon: IconName, icons: usize, cx: &mut TestAppContext) -> usize {
        cx.update(gpui_kit::init);
        let renders = Rc::new(Cell::new(0));
        cx.open_window(size(px(100.), px(100.)), {
            let renders = renders.clone();
            move |_, _| Host {
                icon,
                icons,
                renders,
            }
        });
        cx.run_until_parked();
        let first = renders.get();
        for _ in 0..30 {
            cx.executor().advance_clock(Duration::from_millis(10));
            cx.run_until_parked();
        }
        renders.get() - first
    }

    #[gpui_kit::test]
    fn the_busy_loader_keeps_turning(cx: &mut TestAppContext) {
        assert!(renders_over_time(IconName::LoaderCircle, 1, cx) > 0);
    }

    /// Each icon used to keep its own time, so a page with ten was built ten times as
    /// often as a page with one.
    #[gpui_kit::test]
    fn ten_loaders_redraw_the_page_no_more_than_one(cx: &mut TestAppContext) {
        let ten = renders_over_time(IconName::LoaderCircle, 10, cx);
        assert!((3..=4).contains(&ten), "300ms drew the page {ten} times");
    }

    #[gpui_kit::test]
    fn other_status_icons_stay_still(cx: &mut TestAppContext) {
        assert_eq!(renders_over_time(IconName::CircleCheck, 1, cx), 0);
    }

    #[gpui_kit::test]
    fn reduced_motion_stops_the_turn(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        assert_eq!(renders_over_time(IconName::LoaderCircle, 1, cx), 0);
    }
}
