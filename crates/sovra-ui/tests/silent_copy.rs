//! The window about a Sovra that is running but does not answer.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, TestAppContext, Window, px, size};
use sovra_core::models::InterfaceScale;
use sovra_runtime::Client;
use sovra_ui::{SilentActions, SilentStep, SilentView, design};

const ANSWERS: [SilentStep; 2] = [SilentStep::StillSilent, SilentStep::Done];

fn draw<T>(
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    act: impl FnOnce(&mut Window, &mut App) -> T,
) -> T {
    let value = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            act(window, cx)
        })
        .expect("the window is open");
    cx.run_until_parked();
    value
}

#[gpui_kit::test]
fn it_says_what_stopping_costs_and_both_buttons_work_at_every_size(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            cx.update(|cx| {
                Theme::change(mode, None, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let tries = Arc::new(AtomicUsize::new(0));
            let stops = Arc::new(AtomicUsize::new(0));
            let done = Rc::new(Cell::new(false));
            let actions = SilentActions {
                try_again: {
                    let tries = Arc::clone(&tries);
                    Arc::new(move || ANSWERS[tries.fetch_add(1, Ordering::SeqCst)].clone())
                },
                stop_and_open: {
                    let stops = Arc::clone(&stops);
                    Arc::new(move || {
                        stops.fetch_add(1, Ordering::SeqCst);
                        SilentStep::Failed("Sovra could not be stopped.".into())
                    })
                },
            };
            let outcome = Rc::clone(&done);
            let window: AnyWindowHandle = cx
                .open_window(size(px(width), px(height)), |window, cx| {
                    let view = cx.new(|cx| SilentView::new(actions, outcome, window, cx));
                    Root::new(view, window, cx)
                })
                .into();
            draw(window, cx, |window, _| {
                for id in ["silent-heading", "silent-try-again", "silent-stop"] {
                    let found = window.find(id);
                    let bounds = found.bounds();
                    assert!(
                        found.visible()
                            && bounds.right() <= px(width)
                            && bounds.bottom() <= px(height),
                        "{id} {bounds:?} {mode:?} {width}x{height} {scale}%"
                    );
                }
                assert!(
                    window
                        .find("silent-text")
                        .label()
                        .is_some_and(|text| text.contains("unsaved work is lost")
                            && text.contains("may keep running")),
                    "it says what is lost before the button is pressed"
                );
            });
            // By keyboard: the first control is the harmless one.
            draw(window, cx, |window, cx| window.press("tab", cx));
            for _ in 0..4 {
                if draw(window, cx, |window, _| {
                    window.find("silent-try-again").focused() == Some(true)
                }) {
                    break;
                }
                draw(window, cx, |window, cx| window.press("tab", cx));
            }
            draw(window, cx, |window, cx| window.press("enter", cx));
            assert_eq!(tries.load(Ordering::SeqCst), 1);
            let problem = |cx: &mut TestAppContext| {
                draw(window, cx, |window, _| {
                    window
                        .find("silent-problem")
                        .label()
                        .unwrap_or_default()
                        .to_owned()
                })
            };
            assert_eq!(problem(cx), "Sovra still does not answer.");
            draw(window, cx, |window, cx| window.click("silent-stop", cx));
            assert_eq!(stops.load(Ordering::SeqCst), 1);
            assert_eq!(problem(cx), "Sovra could not be stopped.");
            assert!(!done.get());
            draw(window, cx, |window, cx| {
                window.click("silent-try-again", cx);
            });
            assert!(done.get(), "{mode:?} {width}x{height} {scale}%");
        }
    }
}
