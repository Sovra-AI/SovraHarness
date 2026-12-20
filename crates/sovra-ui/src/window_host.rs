//! Sovra's one window: opening, closing and reopening it, and leaving for good.
//!
//! The app and its window have separate lives. Closing the window while something runs
//! for the person drops only the window: [`Shell`] stays in [`AppWindow`], keeps
//! reading events and is shown again in the next window. Closing with nothing running,
//! and quitting, end Sovra: the runtime saves and stops first, then the app quits.
//!
//! What counts as running is decided by [`Residency`]; what is asked is in
//! [`crate::leaving`].

use gpui_kit::component::TitleBar;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, BorrowAppContext as _, Entity, Global, QuitMode, Task,
    TitlebarOptions, Window, WindowBounds, WindowId, WindowOptions,
};
use sovra_core::Command;
use sovra_core::residency::{
    AfterClose, AfterCloseStep, FINISHED_NOTICE, PresenceCommand, PresenceEvent, Residency,
    WindowState,
};

use crate::leaving::{self, Question};
use crate::{RuntimeClient, Shell, design, remote_control_view::is_remote_input, system_notices};

/// Where the window is in its life.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Phase {
    /// Nothing has been opened yet.
    #[default]
    Starting,
    /// A window is being made. A second request in that moment makes no second one.
    Opening,
    Open,
    /// No window; Sovra stays because something runs, or has just finished.
    Closed,
    /// Saving and stopping. Nothing opens or asks any more.
    Quitting,
    /// The app was told to end.
    Left,
}

#[derive(Default)]
pub(crate) struct AppWindow {
    session_namespace: u128,
    /// Held here, not only by the window, so it outlives each window.
    shell: Option<Entity<Shell>>,
    window: Option<AnyWindowHandle>,
    phase: Phase,
    residency: Residency,
    /// Where the window was, for the next one.
    bounds: Option<WindowBounds>,
    /// The question on screen, if any.
    pub(crate) question: Option<Question>,
    /// The person answered the first-close question in this run.
    told: bool,
    /// The person chose to keep Sovra for the close happening now.
    keep: bool,
    after_close: Option<AfterClose>,
    look_again: Option<Task<()>>,
    /// The waits for the runtime's stop: its end, and the limit on it.
    leaving: Vec<Task<()>>,
}

impl Global for AppWindow {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(AppWindow::default());
    // GPUI's own rule ends the app with its last window on Linux and Windows.
    cx.set_quit_mode(QuitMode::Explicit);
    cx.on_window_closed(window_closed).detach();
    leaving::init(cx);
}

/// Opens the first window and ends the app once the runtime has stopped, whoever
/// asked it to: the person, a signal or `sovra --stop-agents`.
pub fn start(session_namespace: u128, cx: &mut App) {
    cx.global_mut::<AppWindow>().session_namespace = session_namespace;
    let client = cx.global::<RuntimeClient>().0.clone();
    cx.spawn(async move |cx| {
        client.stopped().await;
        cx.update(leave);
    })
    .detach();
    if !show(cx) {
        begin_quit(cx);
    }
}

pub fn phase(cx: &App) -> Phase {
    cx.global::<AppWindow>().phase
}

pub(crate) fn residency(cx: &App) -> Residency {
    cx.global::<AppWindow>().residency
}

pub(crate) fn shell(cx: &App) -> Option<Entity<Shell>> {
    cx.global::<AppWindow>().shell.clone()
}

/// The app's window while one is open.
pub(crate) fn window(cx: &App) -> Option<AnyWindowHandle> {
    cx.global::<AppWindow>().window
}

fn tell_runtime(command: PresenceCommand, cx: &App) {
    let _ = cx
        .global::<RuntimeClient>()
        .0
        .send(Command::Presence(command));
}

/// Brings the window forward, or opens one. `false` when there is none in front
/// afterwards: Sovra is closing, or the window could not open.
pub fn show(cx: &mut App) -> bool {
    match phase(cx) {
        Phase::Quitting | Phase::Left => return false,
        // Whoever asked first is opening it.
        Phase::Opening => return true,
        Phase::Open => {
            if let Some(window) = window(cx)
                && window
                    .update(cx, |_, window, _| {
                        window.activate_window();
                    })
                    .is_ok()
            {
                cx.activate(true);
                return true;
            }
            return false;
        }
        Phase::Starting | Phase::Closed => {}
    }
    let before = phase(cx);
    cx.global_mut::<AppWindow>().phase = Phase::Opening;
    let options = window_options(cx);
    let opened = gpui_kit::open_window(options, cx, |window, cx| {
        if let Some(shell) = shell(cx) {
            shell.update(cx, |shell, cx| shell.reattach(window, cx));
            return shell;
        }
        let session_namespace = cx.global::<AppWindow>().session_namespace;
        cx.new(|cx| Shell::new(session_namespace, window, cx))
    });
    let (window, shell) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            tracing::error!(%error, "failed to open the window");
            cx.global_mut::<AppWindow>().phase = before;
            return false;
        }
    };
    cx.update_global::<AppWindow, _>(|app, _| {
        app.shell = Some(shell);
        app.window = Some(window);
        app.phase = Phase::Open;
        app.keep = false;
        app.after_close = None;
        app.look_again = None;
    });
    let _ = window.update(cx, |_, window, cx| {
        window.on_window_should_close(cx, should_close);
    });
    tell_runtime(PresenceCommand::Window(WindowState::Open), cx);
    cx.activate(true);
    true
}

fn window_options(cx: &App) -> WindowOptions {
    let layout = design::tokens(cx).layout;
    // The place it had, moved back into sight when the displays have changed.
    let displays: Vec<_> = cx.displays().iter().map(|one| one.bounds()).collect();
    let before = cx.global::<AppWindow>().bounds.and_then(|before| {
        let seen = design::on_screen(before.get_bounds(), &displays)?;
        Some(match before {
            WindowBounds::Windowed(_) => WindowBounds::Windowed(seen),
            WindowBounds::Maximized(_) => WindowBounds::Maximized(seen),
            WindowBounds::Fullscreen(_) => WindowBounds::Fullscreen(seen),
        })
    });
    WindowOptions {
        window_bounds: Some(
            before.unwrap_or_else(|| WindowBounds::Windowed(design::initial_window_bounds(cx))),
        ),
        window_min_size: Some(gpui_kit::size(
            layout.window_min_width,
            layout.window_min_height,
        )),
        // Window managers, taskbars and Alt-Tab read this even when the app draws
        // its own title bar; the shell keeps it in step with the open page.
        titlebar: Some(TitlebarOptions {
            title: Some(crate::WINDOW_BRAND.into()),
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    }
}

/// The person pressed the window's close button. `true` lets it close now.
fn should_close(window: &mut Window, cx: &mut App) -> bool {
    let app = cx.global::<AppWindow>();
    let ask = matches!(app.phase, Phase::Open) && app.residency.stays() && !app.told;
    if ask {
        leaving::ask_in(Question::Close, window, cx);
        return false;
    }
    before_close(window, cx);
    true
}

/// [`should_close`] for a close button Sovra draws itself.
pub(crate) fn request_close(window: &mut Window, cx: &mut App) {
    // A phone that shows this window would lose it, and cannot open it again.
    if is_remote_input(cx) {
        return;
    }
    if should_close(window, cx) {
        window.remove_window();
    }
}

/// The person chose to leave Sovra working without its window.
pub(crate) fn keep_working(window: &mut Window, cx: &mut App) {
    cx.update_global::<AppWindow, _>(|app, _| {
        app.told = true;
        app.keep = true;
    });
    before_close(window, cx);
    window.remove_window();
}

/// What must end while the window is still there: a web page lives in a window of its
/// own inside this one, and destroying them in the other order crashes the toolkit.
fn before_close(window: &mut Window, cx: &mut App) {
    let bounds = window.window_bounds();
    cx.global_mut::<AppWindow>().bounds = Some(bounds);
    if let Some(shell) = shell(cx) {
        shell.update(cx, Shell::window_closing);
    }
}

fn window_closed(cx: &mut App, closed: WindowId) {
    let app = cx.global_mut::<AppWindow>();
    if app.window.is_none_or(|window| window.window_id() != closed) {
        return;
    }
    app.window = None;
    app.question = None;
    let keep = std::mem::take(&mut app.keep);
    let (phase, residency) = (app.phase, app.residency);
    tell_runtime(PresenceCommand::Window(WindowState::Closed), cx);
    if phase != Phase::Open {
        return; // Already saving.
    }
    if let Some(shell) = shell(cx) {
        // Again for a window that went without asking (its display is gone).
        shell.update(cx, Shell::window_closing);
    }
    if !residency.stays() && !keep {
        begin_quit(cx);
        return;
    }
    cx.update_global::<AppWindow, _>(|app, _| {
        app.phase = Phase::Closed;
        app.after_close = Some(AfterClose::default());
    });
    // The question has just said the same.
    if residency.stays() && !keep {
        system_notices::post(
            system_notices::SOVRA,
            "Sovra is still running",
            &residency.closed_notice(),
            cx,
        );
    }
    look_after_close(cx);
}

/// With no window: stay, say that everything has finished, or quit.
fn look_after_close(cx: &mut App) {
    let now = cx.background_executor().now();
    let app = cx.global_mut::<AppWindow>();
    if app.phase != Phase::Closed {
        return;
    }
    let residency = app.residency;
    let Some(after_close) = app.after_close.as_mut() else {
        return;
    };
    let wait = match after_close.step(&residency, now) {
        AfterCloseStep::Stay => None,
        AfterCloseStep::JustFinished { quit_in } => {
            system_notices::post(
                system_notices::SOVRA,
                "Your work has finished",
                FINISHED_NOTICE,
                cx,
            );
            Some(quit_in)
        }
        AfterCloseStep::Waiting { quit_in } => Some(quit_in),
        AfterCloseStep::Quit => {
            begin_quit(cx);
            return;
        }
    };
    let look_again = wait.map(|wait| {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(wait).await;
            // Deferred: this very task is replaced by the next look.
            cx.update(|cx| cx.defer(look_after_close));
        })
    });
    cx.global_mut::<AppWindow>().look_again = look_again;
}

/// News from the runtime about staying, showing and stopping.
pub(crate) fn observe(event: &PresenceEvent, cx: &mut App) {
    match event {
        PresenceEvent::Residency(residency) => {
            cx.global_mut::<AppWindow>().residency = *residency;
            // An open question lists what is running.
            if let Some(window) = window(cx) {
                let _ = window.update(cx, |_, window, _| window.refresh());
            }
            look_after_close(cx);
        }
        PresenceEvent::Show { request_id } => {
            let shown = show(cx);
            tell_runtime(
                PresenceCommand::Shown {
                    request_id: *request_id,
                    shown,
                },
                cx,
            );
        }
        PresenceEvent::Stopping(_) => wait_for_stop(cx),
    }
}

/// Saves, stops everything and quits. Asks nothing: callers have asked.
pub(crate) fn begin_quit(cx: &mut App) {
    if matches!(phase(cx), Phase::Quitting | Phase::Left) {
        return;
    }
    let _ = cx.global::<RuntimeClient>().0.send(Command::Shutdown);
    wait_for_stop(cx);
}

/// The runtime is stopping. Says so while a window is open, and leaves when it has
/// stopped or the time for that is over.
fn wait_for_stop(cx: &mut App) {
    if matches!(phase(cx), Phase::Quitting | Phase::Left) {
        return;
    }
    let client = cx.global::<RuntimeClient>().0.clone();
    let late = cx.background_executor().timer(client.stop_time_left());
    let stopped = client.stopped();
    let leaving = vec![
        cx.spawn(async move |cx| {
            stopped.await;
            cx.update(|cx| cx.defer(leave));
        }),
        cx.spawn(async move |cx| {
            late.await;
            client.end_programs();
            cx.update(|cx| cx.defer(leave));
        }),
    ];
    let app = cx.global_mut::<AppWindow>();
    app.phase = Phase::Quitting;
    app.after_close = None;
    app.look_again = None;
    app.leaving = leaving;
    leaving::ask(Question::Saving, cx);
}

fn leave(cx: &mut App) {
    if phase(cx) == Phase::Left {
        return;
    }
    cx.global_mut::<AppWindow>().phase = Phase::Left;
    drop_web_pages(cx);
    cx.quit();
}

/// Before GPUI destroys the windows, however the app came to its end.
pub(crate) fn drop_web_pages(cx: &mut App) {
    if let Some(shell) = shell(cx) {
        shell.update(cx, Shell::window_closing);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui_kit::{Context, TestAppContext};
    use sovra_core::NavTab;
    use sovra_core::plugins::{PluginCommand, WorkspaceCommand, WorkspaceExample};
    use sovra_core::screens::{ScreenCommand, ScreenEvent};
    use sovra_core::voice::VoiceCommand;
    use sovra_runtime::Client;

    use super::*;

    /// The close button Sovra draws itself on Linux is among the controls a phone can
    /// press. A headless window has the system's frame, so this calls what it calls.
    #[gpui_kit::test]
    fn a_phone_cannot_close_the_window(cx: &mut TestAppContext) {
        let (client, _commands, _events, _run) = Client::loopback_running();
        cx.update(|cx| {
            crate::init(client.clone(), cx);
            start(0, cx);
            cx.global_mut::<AppWindow>().residency.working = 1;
        });
        let open = cx.update(|cx| window(cx).unwrap());
        let mut press = |told: bool, phone: bool| {
            cx.update(|cx| {
                cx.global_mut::<AppWindow>().told = told;
                crate::remote_control_view::set_remote_input(phone, cx);
            });
            cx.update_window(open, |_, window, cx| request_close(window, cx))
                .unwrap();
            cx.run_until_parked();
            cx.update(|cx| (phase(cx), cx.global::<AppWindow>().question))
        };
        for told in [false, true] {
            assert_eq!(press(told, true), (Phase::Open, None), "told={told}");
        }
        assert_eq!(press(true, false), (Phase::Closed, None), "the person can");
    }

    /// The order a person cannot see and the toolkit cannot survive the other way.
    #[gpui_kit::test]
    fn web_pages_and_the_microphone_end_before_the_window_and_pages_come_back(
        cx: &mut TestAppContext,
    ) {
        let (client, commands, _events, _run) = Client::loopback_running();
        cx.update(|cx| {
            crate::init(client.clone(), cx);
            start(0, cx);
        });
        let (entry, bytes) = WorkspaceExample::ProjectBoard.package().unwrap();
        let page = Arc::new(entry.verify_package(&bytes).unwrap().workspace.unwrap());
        let act = |cx: &mut TestAppContext, act: &dyn Fn(&mut Shell, &mut Context<Shell>)| {
            cx.update(|cx| shell(cx).unwrap().update(cx, |shell, cx| act(shell, cx)));
            cx.run_until_parked();
        };
        let names = || -> Vec<&'static str> {
            std::iter::from_fn(|| commands.try_recv().ok())
                .filter_map(|command| match command {
                    Command::Plugins(PluginCommand::Workspace(command)) => match command {
                        WorkspaceCommand::Open { .. } => Some("open plugin"),
                        WorkspaceCommand::Close { session: 7 } => Some("close plugin"),
                        _ => None,
                    },
                    Command::Screens(ScreenCommand::Open { .. }) => Some("open screen"),
                    Command::Screens(ScreenCommand::Close { session: 8 }) => Some("close screen"),
                    Command::Voice(VoiceCommand::Stop) => Some("stop voice"),
                    Command::Presence(PresenceCommand::Window(WindowState::Closed)) => {
                        Some("window closed")
                    }
                    _ => None,
                })
                .collect()
        };
        // Both are open, on a page that shows neither: a headless window has no web view.
        act(cx, &|shell, cx| {
            let page = Arc::clone(&page);
            shell.open_screen("garden", cx);
            shell.select_tab(NavTab::Settings, cx);
            shell.screen_event(
                &ScreenEvent::Opened {
                    id: "garden".into(),
                    request_id: 1,
                    session: 8,
                    page: Arc::clone(&page),
                },
                cx,
            );
            let client = cx.global::<RuntimeClient>().0.clone();
            let view =
                cx.new(|cx| crate::plugin_workspace::WorkspaceView::new(7, page, client, cx));
            shell.plugins.workspace = Some((entry.id.clone(), view));
            shell.voice.pending = Some((1, shell.state.session_id.clone()));
        });
        names();
        let open = cx.update(|cx| window(cx).unwrap());
        cx.update_window(open, |_, window, cx| keep_working(window, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            names(),
            [
                "close plugin",
                "close screen",
                "stop voice",
                "window closed"
            ]
        );
        cx.update(|cx| assert!(show(cx)));
        cx.run_until_parked();
        assert_eq!(names(), ["open plugin", "open screen"]);
        cx.update(|cx| {
            assert_eq!(
                shell(cx).unwrap().read(cx).workspace().active_tab,
                NavTab::Settings,
                "the person is where they were"
            );
        });
    }
}
