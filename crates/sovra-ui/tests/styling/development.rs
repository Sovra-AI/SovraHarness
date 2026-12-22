//! Development visibility and its off switch survive small and scaled windows.
use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ScrollDelta, TestAppContext, point, px, size};
use sovra_core::{
    Command, Event,
    development::{DevelopmentCommand, DevelopmentEvent, DevelopmentState},
    models::InterfaceScale,
};
use sovra_runtime::Client;
use sovra_ui::{DevelopmentLaunch, Shell, design};

#[gpui_kit::test]
fn development_badge_and_toggle_work_at_minimum_wide_and_double_size(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale, agent) in [
            (640., 420., 100, "Grok"),
            (2560., 1440., 100, "Codex"),
            (640., 420., 200, "Claude"),
            (2560., 1440., 200, "Agy"),
        ] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                cx.set_global(DevelopmentLaunch::new(
                    12345,
                    &agent.to_ascii_lowercase(),
                    "WindowDetails",
                    "Show who opened Sovra.",
                    "Check the title bar.",
                ));
                Theme::change(mode, None, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
            });
            events
                .send_blocking(Event::Development(DevelopmentEvent::State(
                    DevelopmentState {
                        enabled: true,
                        generation: Some("test".into()),
                        error: None,
                        connection_command: "/path/to/sovra --development-mcp".into(),
                    },
                )))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.find("chat-composer-input").visible());
                let badge = window.find("development-mode-badge");
                assert!(badge.visible());
                let title = window.find("title-bar-page");
                assert_eq!(
                    title.label(),
                    cfg!(debug_assertions).then_some("Chat · WindowDetails")
                );
                let expected = if cfg!(debug_assertions) {
                    format!("Development mode is on. Opened by {agent}. Show test details")
                } else {
                    "Development mode is on. Open Settings".to_owned()
                };
                assert_eq!(badge.label(), Some(expected.as_str()));
                assert!(badge.bounds().right() <= px(width));
                assert!(badge.bounds().bottom() <= window.find("title-bar").bounds().bottom());
                window.click("development-mode-badge", cx);
                window.render_frame(cx);
                if cfg!(debug_assertions) {
                    for (id, label) in [
                        ("development-agent", format!("Opened by {agent}")),
                        (
                            "development-session",
                            "Agent session. WindowDetails".to_owned(),
                        ),
                        ("development-pid", "Sovra process ID  12345".to_owned()),
                        (
                            "development-goal",
                            "Goal. Show who opened Sovra.".to_owned(),
                        ),
                        (
                            "development-test",
                            "What to test. Check the title bar.".to_owned(),
                        ),
                    ] {
                        assert_eq!(window.find(id).label(), Some(label.as_str()));
                    }
                    for id in ["development-settings", "development-done"] {
                        let button = window.find(id);
                        assert!(button.visible());
                        assert!(button.bounds().right() <= px(width));
                        assert!(button.bounds().bottom() <= px(height));
                    }
                    window.click("development-done", cx);
                    window.render_frame(cx);
                    assert!(window.try_find("development-agent").is_none());
                    assert!(window.find("chat-composer-input").visible());
                    window.click("development-mode-badge", cx);
                    window.render_frame(cx);
                    window.click("development-settings", cx);
                }
                for _ in 0..100 {
                    window.render_frame(cx);
                    let toggle = window.find("development-mode-toggle");
                    let pane = window.find("settings-sections").bounds();
                    if toggle.visible()
                        && toggle.bounds().top() >= pane.top()
                        && toggle.bounds().bottom() <= pane.bottom()
                    {
                        break;
                    }
                    window.scroll(
                        "settings-sections",
                        ScrollDelta::Pixels(point(px(0.), px(-30.))),
                        cx,
                    );
                }
                let toggle = window.find("development-mode-toggle");
                assert!(toggle.visible());
                assert!(toggle.bounds().right() <= px(width));
                assert_eq!(toggle.checked(), Some(true));
                window.click("development-mode-toggle", cx);
            })
            .unwrap();
            assert!(
                std::iter::from_fn(|| commands.try_recv().ok()).any(|command| command
                    == Command::Development(DevelopmentCommand::SetEnabled(false)))
            );
            cx.update_window(window.into(), |_, window, _| window.remove_window())
                .unwrap();
        }
    }
}
