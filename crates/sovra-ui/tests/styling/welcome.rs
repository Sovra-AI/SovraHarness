//! What Sovra says in an empty chat fits every window, text size, theme and direction,
//! and leaves the message box alone.

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ScrollDelta, TestAppContext, point, px, size};
use sovra_core::Event;
use sovra_core::models::{InterfaceScale, ModelEvent, UiLanguage};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

#[gpui_kit::test]
fn the_bubble_fits_and_its_buttons_are_reached_at_every_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [
        (640., 420., 100),
        (640., 420., 200),
        (1280., 820., 100),
        (1280., 820., 200),
        (2560., 1440., 100),
    ] {
        for language in ["en", "ar"] {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                let at = format!("{width}x{height}@{scale} {language} {mode:?}");
                let (client, _commands, events) = Client::loopback();
                cx.update(|cx| {
                    sovra_ui::init(client, cx);
                    Theme::change(mode, None, cx);
                });
                let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                    let shell = cx.new(|cx| Shell::new(0, window, cx));
                    Root::new(shell, window, cx)
                });
                let preferences = sovra_core::models::ModelPreferences {
                    language: UiLanguage::from_tag(language),
                    interface_scale: InterfaceScale::from_percent(scale),
                    ..Default::default()
                };
                events
                    .send_blocking(Event::Models(ModelEvent::PreferencesChanged(preferences)))
                    .expect("loopback accepts events");
                cx.run_until_parked();
                cx.update(|cx| {
                    design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                    Theme::change(mode, None, cx);
                });
                cx.update_window(window.into(), |_, window, cx| {
                    for _ in 0..3 {
                        window.render_frame(cx);
                    }
                    let composer = window.find("chat-composer-input").bounds();
                    assert!(
                        composer.bottom() <= px(height),
                        "{at}: the message box stays on screen"
                    );
                    let bird = window.find("chat-bird").bounds();
                    let bubble = window.find("chat-welcome-bubble").bounds();
                    let beside = bird.right() <= bubble.left() || bird.left() >= bubble.right();
                    if beside {
                        // At the small corner, where a speech bubble points.
                        let off = (bird.bottom() - bubble.bottom()).abs();
                        assert!(off <= px(2.), "{at}: {bird:?} beside {bubble:?}");
                    } else {
                        assert!(bird.top() >= bubble.bottom(), "{at}: {bird:?} {bubble:?}");
                    }
                    assert!(
                        beside || scale > 100 || width < 1000.,
                        "{at}: there is room"
                    );
                    for id in ["chat-tip-next", "chat-tip-try", "chat-welcome-tip"] {
                        // A short window scrolls the bubble above the message box.
                        for _ in 0..40 {
                            window.render_frame(cx);
                            let part = window.find(id).bounds();
                            let pane = window.find("chat-welcome").bounds();
                            // What is taller than the pane is read from its first line.
                            let taller = part.size.height > pane.size.height;
                            let off = if taller || part.top() < pane.top() {
                                pane.top() - part.top()
                            } else if part.bottom() > pane.bottom() {
                                pane.bottom() - part.bottom()
                            } else {
                                break;
                            };
                            if off.abs() < px(1.) {
                                break;
                            }
                            window.scroll(
                                "chat-welcome",
                                ScrollDelta::Pixels(point(px(0.), off)),
                                cx,
                            );
                        }
                        let part = window.find(id).bounds();
                        let bubble = window.find("chat-welcome-bubble").bounds();
                        let pane = window.find("chat-welcome").bounds();
                        assert!(
                            part.left() >= bubble.left() && part.right() <= bubble.right(),
                            "{at}: {id} {part:?} stays in the bubble {bubble:?}"
                        );
                        assert!(
                            bubble.left() >= pane.left() && bubble.right() <= pane.right(),
                            "{at}: the bubble {bubble:?} stays in the pane {pane:?}"
                        );
                        assert!(
                            part.top() >= pane.top() - px(1.),
                            "{at}: {id} {part:?} starts below the top of {pane:?}"
                        );
                        assert!(
                            window.find(id).visible(),
                            "{at}: {id} {part:?} can be reached in {pane:?}, over {composer:?}"
                        );
                    }
                    window.remove_window();
                })
                .unwrap();
            }
        }
    }
}
