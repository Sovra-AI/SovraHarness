//! What the Tab key goes to is brought into sight, in areas that scroll and in
//! areas that scroll inside those.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the window or a view is gone"
)]

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Root, Theme, ThemeMode, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, FocusHandle,
    InputEvent as _, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseUpEvent, ParentElement as _, Pixels, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, TestSupportExt as _, Window, div,
    px, size,
};
use sovra_core::models::InterfaceScale;
use sovra_runtime::Client;
use sovra_ui::design;

/// More than fits: buttons, a list that scrolls by itself, a field with its
/// label, a switch, and more buttons.
struct Page {
    focus: FocusHandle,
    around: ScrollHandle,
    list: ScrollHandle,
    name: Entity<InputState>,
}

fn buttons(kind: &str, many: usize, cx: &App) -> Vec<AnyElement> {
    (0..many)
        .map(|at| {
            let id = format!("{kind}-{at}");
            design::button(gpui_kit::SharedString::from(id.clone()), id, cx)
                .map(design::in_sight)
                .into_any_element()
        })
        .collect()
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        div()
            .id("around")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .p(t.space.large)
                    .gap(t.space.large)
                    .children(buttons("first", 6, cx))
                    .child(
                        div()
                            .id("list")
                            .test_support()
                            .h(t.workflow.picker_max_height)
                            .overflow_y_scroll()
                            .child(v_flex().gap(t.space.large).children(buttons("row", 12, cx)))
                            .map(|list| design::follows_keyboard(&self.list, list)),
                    )
                    .children(buttons("middle", 4, cx))
                    .child(
                        v_flex()
                            .gap(t.space.small)
                            .child(div().id("name-label").test_support().child("Name"))
                            .child(Input::new(&self.name).id("name"))
                            .child(design::label_in_sight()),
                    )
                    .child(
                        div()
                            .id("switch-row")
                            .child(Switch::new("switch").label("A switch"))
                            .map(design::group_in_sight),
                    )
                    .children(buttons("last", 6, cx)),
            )
            .map(|page| design::follows_keyboard(&self.around, page))
    }
}

struct Stage {
    window: AnyWindowHandle,
    page: Entity<Page>,
    _runtime: (
        async_channel::Receiver<sovra_core::Command>,
        async_channel::Sender<sovra_core::Event>,
    ),
}

impl Stage {
    fn open(cx: &mut TestAppContext, height: f32) -> Self {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(100), cx);
            Theme::change(ThemeMode::Light, None, cx);
        });
        let mut made = None;
        let window = cx.open_window(size(px(500.), px(height)), |window, cx| {
            let page = cx.new(|cx| Page {
                focus: cx.focus_handle(),
                around: ScrollHandle::new(),
                list: ScrollHandle::new(),
                name: cx.new(|cx| InputState::new(window, cx)),
            });
            made = Some(page.clone());
            Root::new(page, window, cx)
        });
        let stage = Self {
            window: window.into(),
            page: made.unwrap(),
            _runtime: (commands, events),
        };
        stage.with(cx, |window, cx| {
            window.activate_window();
            stage.page.read(cx).focus.clone().focus(window, cx);
            frames(window, cx);
        });
        stage
    }

    fn with<R>(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let result = cx
            .update_window(self.window, |_, window, cx| act(window, cx))
            .unwrap();
        cx.run_until_parked();
        self.settle(cx);
        result
    }

    fn settle(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| frames(window, cx))
            .unwrap();
        cx.run_until_parked();
    }

    /// How far the page and the list in it are scrolled.
    fn offsets(&self, cx: &mut TestAppContext) -> (Pixels, Pixels) {
        self.page
            .read_with(cx, |page, _| (page.around.offset().y, page.list.offset().y))
    }
}

fn frames(window: &mut Window, cx: &mut App) {
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

/// Every control, in the order the Tab key goes through them.
fn order() -> Vec<String> {
    let mut all = Vec::new();
    for (kind, many) in [("first", 6), ("row", 12), ("middle", 4)] {
        all.extend((0..many).map(|at| format!("{kind}-{at}")));
    }
    all.extend(["name".to_owned(), "switch".to_owned()]);
    all.extend((0..6).map(|at| format!("last-{at}")));
    all
}

/// Whether the whole of `id` is inside the window, and inside the list when it
/// is one of its rows.
fn shown(window: &Window, id: &str) -> bool {
    let within = |outer: Bounds<Pixels>, inner: Bounds<Pixels>| {
        inner.top() >= outer.top() - px(1.) && inner.bottom() <= outer.bottom() + px(1.)
    };
    let place = window.find(id.to_owned()).bounds();
    let all = Bounds::new(gpui_kit::Point::default(), window.viewport_size());
    within(all, place) && (!id.starts_with("row") || within(window.find("list").bounds(), place))
}

#[gpui_kit::test]
fn the_tab_key_never_goes_out_of_sight(cx: &mut TestAppContext) {
    // Lower than the list is tall, and lower still than the page.
    for height in [160., 420.] {
        let stage = Stage::open(cx, height);
        let there = order();
        let back: Vec<_> = there.iter().rev().skip(1).cloned().collect();
        for (key, ids) in [("tab", there), ("shift-tab", back)] {
            for id in ids {
                stage.with(cx, |window, cx| {
                    window.press(key, cx);
                });
                stage.with(cx, |window, _| {
                    assert_eq!(
                        window.find(id.clone()).focused(),
                        Some(true),
                        "{key} goes to {id}"
                    );
                    assert!(
                        shown(window, &id),
                        "{key} at {height}: {id} is out of sight"
                    );
                    if id == "name" {
                        assert!(shown(window, "name-label"), "{key}: the words over it");
                    }
                });
            }
        }
    }
}

#[gpui_kit::test]
fn it_moves_only_for_the_keyboard_and_only_when_it_has_to(cx: &mut TestAppContext) {
    let stage = Stage::open(cx, 420.);
    // The first few are in sight already.
    for _ in 0..3 {
        stage.with(cx, |window, cx| window.press("tab", cx));
    }
    assert_eq!(stage.offsets(cx), (px(0.), px(0.)));

    // A person reads on with the wheel, and nothing pulls the page back.
    stage
        .page
        .update(cx, |page, _| design::scroll_by(&page.around, px(-10_000.)));
    stage.settle(cx);
    let (end, _) = stage.offsets(cx);
    assert!(end < px(-100.));
    stage.settle(cx);
    assert_eq!(stage.offsets(cx).0, end);

    // A click on a text box that is cut off by the edge moves nothing.
    let to_box = stage.with(cx, |window, _| window.find("name").bounds());
    stage.page.update(cx, |page, _| {
        design::scroll_by(&page.around, -to_box.top() - to_box.size.height / 4.)
    });
    stage.settle(cx);
    let before = stage.offsets(cx);
    let cut = stage.with(cx, |window, _| window.find("name").bounds());
    assert!(cut.top() < px(0.) && cut.bottom() > px(0.), "{cut:?}");
    stage.with(cx, |window, cx| {
        let position = cut.center();
        // After a key press nothing is under the pointer until it moves.
        window.pointer_move(position, None, cx);
        let button = MouseButton::Left;
        let modifiers = window.modifiers();
        let down = MouseDownEvent {
            button,
            position,
            modifiers,
            click_count: 1,
            first_mouse: false,
        };
        window.dispatch_event(down.to_platform_input(), cx);
        let up = MouseUpEvent {
            button,
            position,
            modifiers,
            click_count: 1,
        };
        window.dispatch_event(up.to_platform_input(), cx);
    });
    stage.with(cx, |window, _| {
        assert_eq!(window.find("name").focused(), Some(true));
    });
    assert_eq!(stage.offsets(cx), before);

    // The next key press goes on from there, and is followed again.
    stage.with(cx, |window, cx| window.press("shift-tab", cx));
    stage.with(cx, |window, _| assert!(shown(window, "middle-3")));
}
