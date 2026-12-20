//! The small window for a Sovra that is running but does not answer.
//!
//! Opening Sovra normally shows the copy that already has the person's saved work. When
//! that copy is stuck, starting a second one on the same data could damage it, and
//! doing nothing would look like a broken icon. So this asks: try again, or stop the
//! stuck copy. It runs before, and without, the runtime.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, TitleBar, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Bounds, Context, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, QuitMode, Render, Role, StatefulInteractiveElement as _, Styled as _, Task,
    TestSupportExt as _, TitlebarOptions, Window, WindowBounds, WindowOptions, div, size,
};

use crate::design::{self, SovraStyled as _, Surface, TextRole};

/// What came of one of the two buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SilentStep {
    /// Sovra's window is open, or a new Sovra was started: nothing left to do here.
    Done,
    StillSilent,
    Failed(String),
}

type Action = Arc<dyn Fn() -> SilentStep + Send + Sync>;

/// What the two buttons do. Both block, so they never run on the UI thread.
#[derive(Clone)]
pub struct SilentActions {
    pub try_again: Action,
    /// Ends the stuck copy, by force if it must, and starts Sovra.
    pub stop_and_open: Action,
}

impl std::fmt::Debug for SilentActions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SilentActions")
    }
}

/// Shows the window until a button has worked or the person closes it. `true` when
/// Sovra is open afterwards. On macOS the process ends in here.
pub fn run_silent(actions: SilentActions) -> bool {
    let done = Rc::new(Cell::new(false));
    let outcome = Rc::clone(&done);
    gpui_kit::application()
        .with_assets(crate::assets::Assets)
        .run(move |cx| {
            // With no display server GPUI opens a window nobody can see, and this
            // would wait in it for ever. The caller has said it in words.
            if cx.compositor_name() == "headless" {
                quit_once_running(cx);
                return;
            }
            gpui_kit::init(cx);
            design::init(cx);
            cx.set_quit_mode(QuitMode::LastWindowClosed);
            let layout = design::tokens(cx).layout;
            let room = size(layout.window_min_width, layout.window_min_height);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, room, cx))),
                window_min_size: Some(room),
                titlebar: Some(TitlebarOptions {
                    title: Some(crate::WINDOW_BRAND.into()),
                    ..TitleBar::title_bar_options()
                }),
                ..TitleBar::window_options()
            };
            let opened = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| SilentView::new(actions, outcome, window, cx))
            });
            if let Err(error) = opened {
                tracing::warn!(%error, "could not ask about the copy that does not answer");
                quit_once_running(cx);
                return;
            }
            cx.activate(true);
        });
    done.get()
}

/// Linux forgets a quit that comes before its event loop has started, which is while
/// `run` sets up; a task runs after that.
fn quit_once_running(cx: &App) {
    cx.spawn(async move |cx| cx.update(|cx| cx.quit())).detach();
}

pub struct SilentView {
    actions: SilentActions,
    done: Rc<Cell<bool>>,
    /// What is being done, while it is.
    doing: Option<&'static str>,
    problem: Option<String>,
    focus: FocusHandle,
    work: Task<()>,
}

impl std::fmt::Debug for SilentView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SilentView")
            .field("doing", &self.doing)
            .field("problem", &self.problem)
            .finish_non_exhaustive()
    }
}

impl SilentView {
    pub fn new(
        actions: SilentActions,
        done: Rc<Cell<bool>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        // Root's Tab bindings need a focus path.
        focus.focus(window, cx);
        Self {
            actions,
            done,
            doing: None,
            problem: None,
            focus,
            work: Task::ready(()),
        }
    }

    fn act(&mut self, action: Action, doing: &'static str, cx: &mut Context<Self>) {
        if self.doing.is_some() {
            return;
        }
        self.doing = Some(doing);
        self.problem = None;
        let work = cx.background_executor().spawn(async move { action() });
        self.work = cx.spawn(async move |view, cx| {
            let step = work.await;
            let _ = view.update(cx, |view, cx| {
                view.doing = None;
                match step {
                    SilentStep::Done => {
                        view.done.set(true);
                        cx.quit();
                    }
                    SilentStep::StillSilent => {
                        view.problem = Some("Sovra still does not answer.".into());
                    }
                    SilentStep::Failed(message) => view.problem = Some(message),
                }
                cx.notify();
            });
        });
        cx.notify();
    }
}

fn said(
    id: &'static str,
    role: Role,
    text: String,
    style: TextRole,
    cx: &App,
) -> impl IntoElement + gpui_kit::Styled + use<> {
    div()
        .id(id)
        .test_support()
        .role(role)
        .aria_label(text.clone())
        .w_full()
        .flex_shrink_0()
        .sovra_text(style, cx)
        .child(text)
}

impl Render for SilentView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        let busy = self.doing.is_some();
        let danger = cx.theme().danger;
        let news = self
            .doing
            .map(|doing| {
                said(
                    "silent-doing",
                    Role::Status,
                    doing.into(),
                    TextRole::Body,
                    cx,
                )
            })
            .or_else(|| {
                let problem = self.problem.clone()?;
                let said = said("silent-problem", Role::Alert, problem, TextRole::Body, cx);
                Some(said.text_color(danger))
            });
        v_flex()
            .track_focus(&self.focus)
            .tab_stop(false)
            .size_full()
            .min_w_0()
            .min_h_0()
            .sovra_surface(Surface::Canvas, cx)
            .child(TitleBar::new())
            .child(
                v_flex()
                    .id("silent-words")
                    .test_support()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .items_center()
                    .p(t.space.large)
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(t.layout.dialog_width)
                            .gap(t.space.medium)
                            .child(said(
                                "silent-heading",
                                Role::Heading,
                                "Sovra is running but does not answer".into(),
                                TextRole::SectionTitle,
                                cx,
                            ))
                            .child(said(
                                "silent-text",
                                Role::Label,
                                "It may only be busy, so try again first. Stopping it gives it \
                                 a minute to save. If it must be ended by force, unsaved work \
                                 is lost and commands it started may keep running."
                                    .into(),
                                TextRole::Body,
                                cx,
                            ))
                            .children(news),
                    ),
            )
            .child(
                h_flex()
                    .id("silent-buttons")
                    .test_support()
                    .w_full()
                    .flex_shrink_0()
                    .flex_wrap()
                    .justify_center()
                    .gap(t.space.small)
                    .p(t.space.medium)
                    .child(
                        design::primary_button("silent-try-again", "Try again", cx)
                            .disabled(busy)
                            .on_click(cx.listener(|view, _, _, cx| {
                                let action = Arc::clone(&view.actions.try_again);
                                view.act(action, "Looking for Sovra…", cx);
                            })),
                    )
                    .child(
                        design::button("silent-stop", "Stop it and open Sovra", cx)
                            .danger()
                            .disabled(busy)
                            .on_click(cx.listener(|view, _, _, cx| {
                                let action = Arc::clone(&view.actions.stop_and_open);
                                view.act(action, "Stopping it. This can take a minute…", cx);
                            })),
                    ),
            )
    }
}
