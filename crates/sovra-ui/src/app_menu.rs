//! Application-level actions, key bindings and the native menu bar.

use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::{Action, App, KeyBinding, Menu, MenuItem, OsAction, actions};
use sovra_core::Command;
use sovra_core::models::{InterfaceScale, ModelCommand};

use crate::{RuntimeClient, design};

actions!(sovra, [Quit, ZoomIn, ZoomOut, ResetZoom]);

pub(crate) fn init(product_name: &'static str, cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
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
    // A single-window app: closing the last window quits, as users expect.
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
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
