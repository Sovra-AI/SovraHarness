//! Floating conversation navigation controls and keyboard shortcuts across window sizes
//! and themes: they fit inside the transcript, never overlap, never shift under the pointer,
//! load earlier messages on Jump to top, and work while the composer has focus.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the window or a view is gone"
)]

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Pixels, TestAppContext, Window, px, size,
};
use sovra_core::chat_history::ChatThread;
use sovra_core::models::InterfaceScale;
use sovra_core::{ChatMessage, Event, Timestamp};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

const CHAT: &str = "chat-scroll-area";
const PILL: &str = "chat-nav-pill";
const TOP: &str = "chat-jump-top";
const PREV: &str = "chat-prev-message";
const NEXT: &str = "chat-next-message";
const JUMP: &str = "chat-jump-latest";
const COMPOSER: &str = "chat-composer-input";
const MESSAGES: usize = 24;

const SIZES: [(f32, f32, u16); 4] = [
    (640., 420., 200),
    (640., 420., 100),
    (1280., 820., 100),
    (2560., 1440., 100),
];
const MODES: [ThemeMode; 2] = [ThemeMode::Light, ThemeMode::Dark];

/// A 24-message conversation whose recent page overflows even the largest test window,
/// so `loaded_from > 0` on open and scrolling is active everywhere.
fn long_conversation() -> ChatThread {
    let mut thread = ChatThread::new("long".to_owned(), Timestamp(1));
    for index in 0..MESSAGES {
        thread.messages.push(if index % 2 == 0 {
            ChatMessage::user(
                format!("u{index}"),
                format!(
                    "Question {index}: {}",
                    "short detail about this topic ".repeat(8)
                ),
                "Earlier",
            )
        } else {
            ChatMessage::assistant(
                format!("a{index}"),
                format!(
                    "Answer {index}: {}",
                    "Here is a clear, steady explanation sentence. ".repeat(18)
                ),
                "Earlier",
                Vec::new(),
            )
        });
    }
    thread
}

struct Chat {
    window: AnyWindowHandle,
    _runtime: (
        async_channel::Receiver<sovra_core::Command>,
        async_channel::Sender<Event>,
    ),
}

impl Chat {
    fn open(
        cx: &mut TestAppContext,
        (width, height, scale): (f32, f32, u16),
        mode: ThemeMode,
    ) -> Self {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            Theme::change(mode, None, cx);
        });
        let mut shell = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        events
            .send_blocking(Event::ChatHistoryLoaded {
                threads: vec![long_conversation()],
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        let shell = shell.unwrap();
        cx.update(|cx| shell.update(cx, |shell, cx| shell.select_thread("long", cx)));
        let chat = Self {
            window: window.into(),
            _runtime: (commands, events),
        };
        chat.with(cx, |window, _| window.activate_window());
        chat
    }

    fn with<R>(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let result = cx
            .update_window(self.window, |_, window, cx| {
                frames(window, cx);
                let result = act(window, cx);
                frames(window, cx);
                result
            })
            .unwrap();
        cx.run_until_parked();
        result
    }
}

fn frames(window: &mut Window, cx: &mut App) {
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

fn assert_inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>, label: &str) {
    assert!(
        inner.left() >= outer.left()
            && inner.right() <= outer.right()
            && inner.top() >= outer.top()
            && inner.bottom() <= outer.bottom(),
        "{label}: {inner:?} overflows {outer:?}"
    );
}

#[gpui_kit::test]
fn chat_navigation_pill_and_shortcuts_work_across_sizes_and_themes(cx: &mut TestAppContext) {
    for mode in MODES {
        for size in SIZES {
            let label = format!("{mode:?} {size:?}");
            let chat = Chat::open(cx, size, mode);

            let prev_x = chat.with(cx, |window, _| {
                let area = window.find(CHAT).bounds();
                for id in [PILL, TOP, PREV, NEXT] {
                    let bounds = window.find(id).bounds();
                    assert_inside(bounds, area, &format!("{label} tail {id}"));
                }
                assert!(
                    window.try_find(JUMP).is_none(),
                    "{label}: Jump to latest must stay hidden at the tail"
                );
                window.find(PREV).bounds().left()
            });

            // Clicking Previous message reveals Jump to latest without shifting the pill.
            chat.with(cx, |window, cx| {
                window.click(PREV, cx);
            });
            chat.with(cx, |window, _| {
                let area = window.find(CHAT).bounds();
                let pill = window.find(PILL).bounds();
                let jump = window
                    .try_find(JUMP)
                    .unwrap_or_else(|| panic!("{label}: Jump to latest did not appear"))
                    .bounds();
                assert_inside(jump, area, &format!("{label} Jump to latest"));
                assert_inside(pill, area, &format!("{label} pill after scroll"));
                assert!(
                    !jump.intersects(&pill),
                    "{label}: Jump to latest {jump:?} overlaps nav pill {pill:?}"
                );
                let prev_after = window.find(PREV).bounds().left();
                assert!(
                    (prev_after - prev_x).abs() < px(0.5),
                    "{label}: Previous message shifted horizontally from {prev_x:?} to {prev_after:?}"
                );
            });

            // Jump to top loads all earlier messages, disables itself, and keeps Jump to latest.
            chat.with(cx, |window, cx| {
                window.click(TOP, cx);
            });
            chat.with(cx, |window, _| {
                assert!(
                    window
                        .try_find(("user-text", 0usize))
                        .is_some_and(|el| el.visible()),
                    "{label}: message 0 should be visible after Jump to top"
                );
                assert_eq!(
                    window.find(TOP).disabled(),
                    Some(true),
                    "{label}: Jump to top should be disabled at the top"
                );
                assert!(
                    window.try_find(JUMP).is_some(),
                    "{label}: Jump to latest should stay visible at the top"
                );
            });

            // Jump to latest returns to the tail and hides itself.
            chat.with(cx, |window, cx| {
                window.click(JUMP, cx);
            });
            chat.with(cx, |window, _| {
                assert!(
                    window.try_find(JUMP).is_none(),
                    "{label}: Jump to latest should disappear at the tail"
                );
            });

            // Alt+Home and Alt+End work even when the composer text box has focus.
            chat.with(cx, |window, cx| {
                window.click(COMPOSER, cx);
                window.press("alt-home", cx);
            });
            chat.with(cx, |window, _| {
                assert!(
                    window
                        .try_find(("user-text", 0usize))
                        .is_some_and(|el| el.visible()),
                    "{label}: message 0 should be visible after Alt+Home"
                );
                assert!(
                    window.try_find(JUMP).is_some(),
                    "{label}: Jump to latest should appear after Alt+Home"
                );
            });
            chat.with(cx, |window, cx| {
                window.press("alt-end", cx);
            });
            chat.with(cx, |window, _| {
                assert!(
                    window.try_find(JUMP).is_none(),
                    "{label}: Jump to latest should disappear after Alt+End"
                );
            });

            chat.with(cx, |window, _| window.remove_window());
        }
    }
}

/// The track must receive native pointer events over the transcript.
#[gpui_kit::test]
fn dragging_the_scrollbar_moves_the_conversation(cx: &mut TestAppContext) {
    use gpui_kit::{MouseButton, point, test::TestEventExt as _};

    let chat = Chat::open(cx, SIZES[2], ThemeMode::Dark);
    chat.with(cx, |window, cx| window.click(TOP, cx));
    chat.with(cx, |window, cx| {
        let pane = window.find(CHAT).bounds();
        let x = pane.right() - px(6.);
        let from = point(x, pane.top() + px(14.));
        let to = point(x, pane.bottom() - px(14.));
        window.pointer_move(from, None, cx);
        window.pointer_down(from, MouseButton::Left, cx);
        window.pointer_move(to, Some(MouseButton::Left), cx);
        window.pointer_up(to, MouseButton::Left, cx);
    });
    chat.with(cx, |window, _| {
        assert!(
            !window
                .try_find(("user-text", 0usize))
                .is_some_and(|row| row.visible())
        );
        assert!(window.find(("assistant-answer", MESSAGES - 1)).visible());
    });
}
