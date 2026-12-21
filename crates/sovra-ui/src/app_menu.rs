//! Application-level actions, key bindings and the native menu bar.

use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::{Action, App, KeyBinding, Menu, MenuItem, OsAction, actions};
use sovra_core::Command;
use sovra_core::models::{InterfaceScale, ModelCommand};

use crate::{RuntimeClient, design};

actions!(sovra, [Quit, ZoomIn, ZoomOut, ResetZoom]);

pub(crate) fn init(product_name: &'static str, cx: &mut App) {
    cx.on_action(|_: &Quit, cx| crate::leaving::request_quit(cx));
    cx.on_action(|_: &ZoomIn, cx| zoom(design::interface_scale(cx).larger(), cx));
    cx.on_action(|_: &ZoomOut, cx| zoom(design::interface_scale(cx).smaller(), cx));
    cx.on_action(|_: &ResetZoom, cx| zoom(InterfaceScale::default(), cx));
    let shortcuts: [(&str, Box<dyn Action>); 5] = [
        ("secondary-q", Box::new(Quit)),
        // Browser/Zed conventions; `=` is the unshifted `+` key on most layouts.
        ("secondary-=", Box::new(ZoomIn)),
        ("secondary-+", Box::new(ZoomIn)),
        ("secondary--", Box::new(ZoomOut)),
        ("secondary-0", Box::new(ResetZoom)),
    ];
    let bindings = shortcuts.map(|(key, action)| {
        KeyBinding::load(key, action, None, false, None, cx)
            .expect("built-in app shortcuts are valid on every platform")
    });
    cx.bind_keys(bindings);
    cx.set_menus([
        Menu {
            name: product_name.into(),
            items: vec![MenuItem::action(format!("Quit {product_name}"), Quit)],
            disabled: false,
        },
        // Every Mac app has an Edit menu. Without one, Edit ▸ Paste is missing from the
        // menu bar, and dictation and clipboard tools that paste through the standard
        // `paste:` command find nothing to press. The items act on the focused text box
        // and grey out when nothing can take them.
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::os_action("Undo", Undo, OsAction::Undo),
                MenuItem::os_action("Redo", Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", Cut, OsAction::Cut),
                MenuItem::os_action("Copy", Copy, OsAction::Copy),
                MenuItem::os_action("Paste", Paste, OsAction::Paste),
                MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            ],
            disabled: false,
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Actual Size", ResetZoom),
                MenuItem::action("Zoom In", ZoomIn),
                MenuItem::action("Zoom Out", ZoomOut),
            ],
            disabled: false,
        },
    ]);
}

/// Applies the level immediately, then persists it with the other preferences.
pub(crate) fn zoom(scale: InterfaceScale, cx: &mut App) {
    design::set_interface_scale(scale, cx);
    let command = Command::Models(ModelCommand::SetInterfaceScale { scale });
    if let Err(error) = cx.global::<RuntimeClient>().0.send(command) {
        tracing::warn!(%error, "could not save the interface size");
    }
}

/// Capture before a scrollable child (including the terminal) consumes the wheel.
/// The listener belongs to this frame, and fractional motion to this window.
pub(crate) fn wheel_zoom() -> impl gpui_kit::IntoElement {
    use gpui_kit::{
        Modifiers, ScrollDelta, ScrollEvent, ScrollSource, Styled as _, TouchPhase, canvas,
    };
    canvas(
        |_, window, cx| window.use_state(cx, |_, _| 0_f32),
        |_, travel, window, _| {
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if !phase.capture() || event.source != ScrollSource::Pointer {
                    return;
                }
                let ctrl = event.modifiers == Modifiers::control();
                if !ctrl || event.touch_phase == TouchPhase::Cancelled {
                    travel.update(cx, |sum, _| *sum = 0.);
                    return;
                }
                let lines = match event.delta {
                    ScrollDelta::Lines(delta) => delta.y,
                    ScrollDelta::Pixels(delta) => delta.y / window.line_height(),
                };
                if lines != 0. {
                    cx.stop_propagation();
                    window.prevent_default();
                }
                // A wheel notch can span several lines. For smooth scrolling,
                // accumulate one line of motion before changing the size.
                let step = travel.update(cx, |sum, _| {
                    if !event.delta.precise() {
                        *sum = 0.;
                        return lines;
                    }
                    if event.touch_phase == TouchPhase::Started || *sum * lines < 0. {
                        *sum = 0.;
                    }
                    let total = *sum + lines;
                    *sum = if event.touch_phase == TouchPhase::Ended {
                        0.
                    } else {
                        total.fract()
                    };
                    total.trunc()
                });
                if step == 0. {
                    return;
                }
                let current = design::interface_scale(cx);
                let next = if step > 0. {
                    current.larger()
                } else {
                    current.smaller()
                };
                if next != current {
                    zoom(next, cx);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}
