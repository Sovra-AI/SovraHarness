//! The main-window explorer remains reachable and readable at every supported size.

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use sovra_core::models::InterfaceScale;
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

#[gpui_kit::test]
fn explorer_control_fits_the_sidebar_at_minimum_wide_and_double_text(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let (client, _commands, _events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                Theme::change(mode, None, cx);
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                Root::new(shell, window, cx)
            });
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                for _ in 0..4 {
                    window.render_frame(cx);
                }
                let button = window.find("file-explorer");
                assert!(button.visible());
                assert_eq!(button.label(), Some("File explorer"));
                let bounds = button.bounds();
                let sidebar = window.find("sovra-sidebar").bounds();
                assert!(
                    bounds.left() >= sidebar.left() && bounds.right() <= sidebar.right(),
                    "{mode:?} {width} at {scale}%: button {bounds:?} exceeds sidebar {sidebar:?}"
                );
                window.click("file-explorer", cx);
                window.render_frame(cx);
                assert!(window.find("file-explorer-page").visible());
                assert!(window.find("file-explorer-choose").visible());
                window.remove_window();
            })
            .expect("explorer window");
        }
    }
}
