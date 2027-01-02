//! The form before a new screen fits any window, and its answers are what is sent.

use std::fmt::Write as _;

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use sovra_core::models::InterfaceScale;
use sovra_core::screens::{AskChoice, AskQuestion, ScreenQuestions};
use sovra_core::{AgUiWidget, Command, Event};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

#[gpui_kit::test]
fn questions_fit_any_window_and_send_what_was_chosen(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let where_ = format!("{width}×{height} at {scale}% {mode:?}");
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.unwrap();
            let choice = |label: &str| AskChoice {
                label: label.into(),
                detail: "A longer explanation that has to wrap in a narrow window".into(),
            };
            let form = ScreenQuestions {
                questions: vec![AskQuestion {
                    question: "What do you want to see first?".into(),
                    choices: vec![choice("Deadlines"), choice("Money")],
                    several: false,
                }],
            }
            .checked()
            .unwrap();
            let session_id = cx.read(|cx| shell.read(cx).workspace().session_id.clone());
            events
                .send_blocking(Event::AgUiSurface {
                    session_id,
                    widget: AgUiWidget::ScreenQuestions(form),
                })
                .unwrap();
            let settle = |cx: &mut TestAppContext| {
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(16));
                cx.run_until_parked();
            };
            settle(cx);
            let press = |id: usize, cx: &mut TestAppContext| {
                cx.update_window(window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    let form = window.find(("screen-questions", 0usize)).bounds();
                    let button = window.find(("screen-choice", id)).bounds();
                    assert!(
                        form.right() <= px(width) + px(1.)
                            && button.left() >= form.left()
                            && button.right() <= form.right() + px(1.),
                        "a choice leaves the form at {where_}: {button:?} in {form:?}"
                    );
                    window.click(("screen-choice", id), cx);
                })
                .unwrap();
                settle(cx);
            };
            // Two choices stand side by side where the card has room for both,
            // and one under the other in a small window with large text.
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let first = window.find(("screen-choice", 0usize)).bounds();
                let second = window.find(("screen-choice", 1usize)).bounds();
                if width > 2000. {
                    assert!(
                        second.left() >= first.right() && second.top() < first.bottom(),
                        "two columns at {where_}: {first:?} {second:?}"
                    );
                    assert!(
                        (first.size.width - second.size.width).abs() <= px(1.),
                        "equal columns at {where_}: {first:?} {second:?}"
                    );
                } else if scale == 200 {
                    assert!(
                        second.top() >= first.bottom(),
                        "one column at {where_}: {first:?} {second:?}"
                    );
                }
            })
            .unwrap();
            // One answer only: the second press replaces the first.
            if height > 1000. {
                press(0, cx);
                press(1, cx);
                cx.update_window(window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    window.click(("screen-answers-send", 0usize), cx);
                })
                .unwrap();
                settle(cx);
                let mut sent = String::new();
                while let Ok(command) = commands.try_recv() {
                    let _ = write!(sent, "{command:?}");
                    let _: &Command = &command;
                }
                assert!(
                    sent.contains("What do you want to see first? Money")
                        && sent.contains("You choose the rest"),
                    "{where_}: {sent}"
                );
            } else {
                cx.update_window(window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    let form = window.find(("screen-questions", 0usize)).bounds();
                    assert!(
                        form.left() >= px(0.) && form.right() <= px(width) + px(1.),
                        "the form leaves the window at {where_}: {form:?}"
                    );
                })
                .unwrap();
            }
            cx.update_window(window.into(), |_, window, _| window.remove_window())
                .unwrap();
        }
    }
}
