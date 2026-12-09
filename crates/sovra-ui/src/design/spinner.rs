//! The turning "working on it" icon.
//!
//! `IconName::LoaderCircle` means "busy" everywhere in Sovra. Drawn still it reads as
//! frozen, so it always turns. GPUI shows one still frame when the person asks for
//! reduced motion, so no reduced-motion branch is needed here.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::button::Button;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::{Animation, AnimationExt as _, AnyElement, IntoElement, Transformation, percentage};

/// One full turn.
const TURN: Duration = Duration::from_millis(900);
/// Most spinners sit in views drawn by `Shell::render`, where every animation frame
/// redraws the whole window; this keeps the turn smooth without a frame per refresh.
const TURN_FPS: f32 = 30.;

/// A loader icon that turns. Style the icon (size, colour) before passing it in.
pub fn spinner(icon: Icon) -> AnyElement {
    icon.with_animation(
        "sovra-spinner",
        // Synced to one app clock: every spinner on screen turns together, and one a
        // list redraws under a new id carries on instead of restarting.
        Animation::new(TURN).repeat_synced().with_max_fps(TURN_FPS),
        |icon, turn| icon.transform(Transformation::rotate(percentage(turn))),
    )
    .into_any_element()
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
/// button stays pressable, for buttons that still do something while work runs.
pub fn with_status_icon(button: Button, name: IconName) -> Button {
    if is_busy(name) {
        button.icon(Spinner::new().icon(Icon::new(name)))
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
        renders: Rc<Cell<usize>>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.renders.set(self.renders.get() + 1);
            div().child(status_icon(self.icon, |icon| icon))
        }
    }

    /// Renders the icon, lets 300ms pass, and counts how often it was drawn.
    fn renders_over_time(icon: IconName, cx: &mut TestAppContext) -> usize {
        cx.update(gpui_kit::init);
        let renders = Rc::new(Cell::new(0));
        cx.open_window(size(px(100.), px(100.)), {
            let renders = renders.clone();
            move |_, _| Host { icon, renders }
        });
        cx.run_until_parked();
        let first = renders.get();
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        renders.get() - first
    }

    #[gpui_kit::test]
    fn the_busy_loader_keeps_turning(cx: &mut TestAppContext) {
        assert!(renders_over_time(IconName::LoaderCircle, cx) > 0);
    }

    #[gpui_kit::test]
    fn other_status_icons_stay_still(cx: &mut TestAppContext) {
        assert_eq!(renders_over_time(IconName::CircleCheck, cx), 0);
    }

    #[gpui_kit::test]
    fn reduced_motion_stops_the_turn(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        assert_eq!(renders_over_time(IconName::LoaderCircle, cx), 0);
    }
}
