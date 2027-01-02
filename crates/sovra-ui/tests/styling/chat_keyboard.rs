//! The Tab key through a conversation: what has the keyboard is in sight, and nothing lies
//! over it.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the window or a view is gone"
)]

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, ElementId, Pixels, ScrollDelta, TestAppContext,
    Window, point, px, size,
};
use serde_json::json;
use sovra_core::chat_history::ChatThread;
use sovra_core::models::InterfaceScale;
use sovra_core::work::{StepCall, WorkActivity};
use sovra_core::workflow_chat::{RunByName, workflow_chat_line};
use sovra_core::workflows::{RunId, WorkflowId};
use sovra_core::{AgUiWidget, ChatMessage, Event, Timestamp};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

const CHAT: &str = "chat-scroll-area";
const JUMP: &str = "chat-jump-latest";
const TURNS: usize = 4;

/// Questions with an answer each: steps, words, code, and the buttons under them.
fn conversation() -> ChatThread {
    let mut thread = ChatThread::new("long".to_owned(), Timestamp(1));
    for turn in 0..TURNS {
        thread.messages.push(ChatMessage::user(
            format!("q{turn}"),
            "How do I count the files?",
            "Earlier",
        ));
        let mut work = WorkActivity::default();
        work.start(StepCall {
            id: "one",
            helper: "",
            helper_name: "",
            tool: "read_web_page",
            args: &json!({"url": "https://example.com"}),
            asks_helper: None,
            title: None,
            at_ms: 0,
        });
        work.finish_step("one", true, 2_000);
        work.finish(true, 3_000);
        let words = "Count them one by one, and write each number down.\n\n".repeat(4);
        let answer = ChatMessage::assistant(
            format!("a{turn}"),
            format!("{words}```sh\nls | wc -l\n```\n\n{words}"),
            "Earlier",
            vec![AgUiWidget::WorkLog(work)],
        );
        thread.messages.push(answer);
    }
    thread
}

/// The line about a run that was started by its name, with the button that leads to it.
fn started_by_name() -> ChatMessage {
    let workflow = WorkflowId::from("wf-1");
    let words = "Started \"Morning summary\". Running.";
    let mut line = workflow_chat_line(&workflow, "line", words, Timestamp(1));
    line.widgets = vec![AgUiWidget::WorkflowRun(RunByName {
        workflow,
        title: "Morning summary".to_owned(),
        run: Some(RunId::from("run-1")),
        over: false,
    })];
    line
}

struct Chat {
    window: AnyWindowHandle,
    _runtime: (
        async_channel::Receiver<sovra_core::Command>,
        async_channel::Sender<Event>,
    ),
}

impl Chat {
    fn open(cx: &mut TestAppContext, size: (f32, f32, u16)) -> Self {
        Self::open_with(cx, size, conversation())
    }

    fn open_with(
        cx: &mut TestAppContext,
        (width, height, scale): (f32, f32, u16),
        thread: ChatThread,
    ) -> Self {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            Theme::change(ThemeMode::Light, None, cx);
        });
        let mut shell = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        events
            .send_blocking(Event::ChatHistoryLoaded {
                threads: vec![thread],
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

/// The control of the conversation that has the keyboard, and where it is.
fn in_the_chat(window: &Window) -> Option<(ElementId, Bounds<Pixels>)> {
    let mut all: Vec<ElementId> = vec!["copy-code".into(), "save-code".into()];
    for index in 0..=TURNS * 2 {
        for name in [
            "voice-read-message",
            "copy-user-message",
            "work-log-toggle",
            "copy-message",
            "save-message",
            "record-decision",
            "workflow-line-open",
        ] {
            all.push((name, index).into());
        }
    }
    all.into_iter().find_map(|id| {
        let has = window
            .find_all(id.clone())
            .into_iter()
            .find(|one| one.focused() == Some(true))?;
        Some((id, has.bounds()))
    })
}

/// Presses `key` until the keyboard is out of the conversation. Says what had it there, and
/// which of that was not in sight.
fn walk(chat: &Chat, cx: &mut TestAppContext, key: &str) -> (Vec<ElementId>, Vec<String>) {
    let (mut seen, mut hidden) = (Vec::new(), Vec::new());
    for _ in 0..80 {
        chat.with(cx, |window, cx| window.press(key, cx));
        let Some((id, out_of_sight)) = chat.with(cx, |window, _| has_the_keyboard(window)) else {
            break;
        };
        hidden.extend(out_of_sight);
        seen.push(id);
    }
    (seen, hidden)
}

/// What has the keyboard in the conversation, and where it is when that is not in sight.
fn has_the_keyboard(window: &Window) -> Option<(ElementId, Option<String>)> {
    let (id, place) = in_the_chat(window)?;
    let (area, over) = (
        window.find(CHAT).bounds(),
        [JUMP, "chat-nav-pill"]
            .into_iter()
            .filter_map(|id| window.try_find(id).map(|one| one.bounds()))
            .find(|bounds| place.intersects(bounds)),
    );
    let inside = place.top() >= area.top() - px(1.) && place.bottom() <= area.bottom() + px(1.);
    let hidden = !inside || over.is_some();
    let place = hidden.then(|| format!("{id:?} at {place:?} in {area:?} under {over:?}"));
    Some((id, place))
}

const SIZES: [(f32, f32, u16); 3] = [(640., 420., 200), (640., 420., 100), (1280., 820., 100)];

#[gpui_kit::test]
fn the_tab_key_in_a_conversation_goes_nowhere_out_of_sight(cx: &mut TestAppContext) {
    for size in SIZES {
        let chat = Chat::open(cx, size);
        // Up from the message box.
        chat.with(cx, |window, cx| {
            window.click("sovra-composer-container", cx);
        });
        for _ in 0..12 {
            if chat.with(cx, |window, _| in_the_chat(window).is_some()) {
                break;
            }
            chat.with(cx, |window, cx| window.press("shift-tab", cx));
        }
        let (up, hidden) = walk(&chat, cx, "shift-tab");
        assert!(up.len() > 3, "{size:?}: up through {up:?}");
        assert!(hidden.is_empty(), "{size:?}: up, {hidden:#?}");

        // And down again from the first control that is drawn.
        chat.with(cx, |window, cx| window.press("tab", cx));
        let (down, hidden) = walk(&chat, cx, "tab");
        assert!(down.len() > 3, "{size:?}: down through {down:?}");
        assert!(hidden.is_empty(), "{size:?}: down, {hidden:#?}");
        chat.with(cx, |window, _| window.remove_window());
    }
}

#[gpui_kit::test]
fn the_way_to_a_run_that_was_started_by_name_is_in_sight(cx: &mut TestAppContext) {
    for size in SIZES {
        let mut thread = conversation();
        thread.messages.push(started_by_name());
        let chat = Chat::open_with(cx, size, thread);
        // Read a little further up, so that the line is half out of sight.
        chat.with(cx, |window, cx| {
            let up = ScrollDelta::Pixels(point(px(0.), px(40.)));
            window.scroll(CHAT, up, cx);
        });
        chat.with(cx, |window, cx| {
            assert!(window.try_find(JUMP).is_some(), "{size:?}: not at the end");
            window.click("sovra-composer-container", cx);
        });
        let mut found = None;
        for _ in 0..12 {
            chat.with(cx, |window, cx| window.press("shift-tab", cx));
            found = chat.with(cx, |window, _| has_the_keyboard(window));
            if found.is_some() {
                break;
            }
        }
        let (id, hidden) = found.expect("the keyboard gets to the conversation");
        assert_eq!(id, ("workflow-line-open", TURNS * 2).into(), "{size:?}");
        assert_eq!(hidden, None, "{size:?}");
        chat.with(cx, |window, _| window.remove_window());
    }
}

/// A conversation opens at its end, with the rows above it never drawn. The wheel goes back to
/// its first message.
#[gpui_kit::test]
fn the_wheel_goes_back_to_the_first_message_of_a_conversation_that_was_just_opened(
    cx: &mut TestAppContext,
) {
    let chat = Chat::open(cx, (1200., 600., 100));
    let first = || ElementId::from(("user-text", 0_usize));
    chat.with(cx, |window, cx| {
        for _ in 0..200 {
            if window.try_find(first()).is_some() {
                return;
            }
            super::workflow_building::wheel_over(window, CHAT, px(60.), cx);
        }
        let seen: Vec<_> = (0..2 * TURNS)
            .filter(|at| {
                window.try_find(("user-text", *at)).is_some()
                    || window.try_find(("message-actions", *at)).is_some()
            })
            .collect();
        panic!("the wheel never came to the first message, only to {seen:?}");
    });
}
