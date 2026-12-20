//! The Code page's terminal: colours a program asks for, looking back through
//! earlier output, and typing, at the minimum window, a wide one and 200% text,
//! in both themes.

use super::code_workspace::{deliver, open_more};
use super::knowledge_profile::settle;
use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ScrollDelta, TestAppContext, point, px, size};
use sovra_core::{
    NavTab,
    code::{
        CodeCommand, CodeEvent, CodeSessionSummary, PermissionMode,
        console::{ConsoleColor, ConsoleRun, ConsoleScreen, ConsoleStyle, PANE_ROWS},
    },
    models::InterfaceScale,
};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

/// The next terminal command the page sent, looking past everything else and
/// past the width the page gives the terminal once it has measured its box.
fn take(commands: &async_channel::Receiver<sovra_core::Command>, at: &str) -> CodeCommand {
    let seen: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    seen.iter()
        .find_map(|command| match command {
            sovra_core::Command::Code(
                command @ (CodeCommand::ConsoleOpen { .. }
                | CodeCommand::ConsoleInput { .. }
                | CodeCommand::ConsoleScroll { .. }
                | CodeCommand::ConsoleClose { .. }),
            ) => Some(command.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{at}: no terminal command among {seen:?}"))
}

/// Scrolls the strip until the middle of the terminal, where clicks and the wheel
/// land, is in view: at the smallest window the terminal is taller than its strip.
fn aim(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    for _ in 0..200 {
        window.render_frame(cx);
        let strip = window.find("code-strip-scroll").bounds();
        let middle = window.find("code-console").bounds().center().y;
        if middle < strip.top() {
            let up = strip.top() - middle + px(4.);
            window.scroll(
                "code-strip-scroll",
                ScrollDelta::Pixels(point(px(0.), up)),
                cx,
            );
        } else if middle > strip.bottom() {
            let down = middle - strip.bottom() + px(4.);
            window.scroll(
                "code-strip-scroll",
                ScrollDelta::Pixels(point(px(0.), -down)),
                cx,
            );
        } else {
            return;
        }
    }
    panic!("the terminal could not be brought into view");
}

fn session() -> CodeSessionSummary {
    CodeSessionSummary {
        last_active: None,
        number: Some(1),
        thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
        engine: None,
        agent: None,
        id: "t".into(),
        title: "Garden website".into(),
        folder: "/projects/garden".into(),
        mode: PermissionMode::Manual,
        model: None,
        draft: String::new(),
        archived: false,
        device: None,
        language: None,
        worktree_root: None,
        project: None,
    }
}

/// A full screen with colours on it: a test run's green and red, a status bar, and
/// a line as long as the terminal is wide.
fn screen(history: u32, scrolled: u32) -> ConsoleScreen {
    let plain = ConsoleStyle::default();
    let ink = |index| ConsoleStyle {
        fg: ConsoleColor::Indexed(index),
        ..plain
    };
    let mut rows = vec![String::new(); usize::from(PANE_ROWS)];
    let mut styles = vec![Vec::new(); usize::from(PANE_ROWS)];
    rows[0] = "ok    garden::beds".into();
    styles[0] = vec![ConsoleRun {
        chars: 2,
        style: ink(2),
    }];
    rows[1] = "FAIL  garden::paths".into();
    styles[1] = vec![ConsoleRun {
        chars: 4,
        style: ConsoleStyle {
            bold: true,
            ..ink(1)
        },
    }];
    rows[2] = "x".repeat(120);
    rows[3] = " NORMAL  notes.txt".into();
    styles[3] = vec![ConsoleRun {
        chars: 120,
        style: ConsoleStyle {
            bg: ConsoleColor::Rgb(40, 60, 120),
            fg: ConsoleColor::Indexed(231),
            ..plain
        },
    }];
    rows[usize::from(PANE_ROWS) - 1] = "$ ".into();
    ConsoleScreen {
        rows,
        styles,
        history,
        scrolled,
        cursor: (scrolled == 0).then_some((PANE_ROWS - 1, 2)),
        cols: 120,
        title: String::new(),
        ended: None,
    }
}

#[gpui_kit::test]
fn the_terminal_shows_colours_and_earlier_output_at_every_size(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        for (width, height, scale) in [
            (640., 420., 100),
            (1280., 820., 100),
            (2560., 1440., 100),
            (640., 420., 200),
        ] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                Theme::change(mode, Some(window), cx);
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(0, window, cx);
                    shell.select_tab(NavTab::Code, cx);
                    shell
                });
                Root::new(shell, window, cx)
            });
            let at = format!("{mode:?} {width}x{height} at {scale}%");
            deliver(
                &events,
                CodeEvent::Loaded {
                    sessions: Vec::new(),
                    sandboxed: false,
                },
                cx,
            );
            deliver(&events, CodeEvent::Opened(session()), cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                // A narrow bar keeps Terminal under More.
                if window.try_find("code-console-open").is_some() {
                    window.click("code-console-open", cx);
                } else {
                    open_more(window, cx);
                    super::code_workspace::reveal(
                        window,
                        "code-strip-scroll",
                        "code-more-console",
                        cx,
                    );
                    window.click("code-more-console", cx);
                }
            })
            .unwrap();
            settle(cx);
            assert!(
                matches!(take(&commands, &at), CodeCommand::ConsoleOpen { .. }),
                "{at}: the terminal was asked for"
            );
            deliver(
                &events,
                CodeEvent::Console {
                    session_id: "t".into(),
                    console: 1,
                    screen: Some(screen(40, 0)),
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let panel = window.find("code-console-panel").bounds();
                let view = window.viewport_size();
                assert!(
                    panel.left() >= px(0.) && panel.right() <= view.width + px(1.),
                    "{at}: the terminal stays inside the window: {panel:?}"
                );
                let terminal = window.find("code-console").bounds();
                assert!(
                    terminal.left() >= panel.left() && terminal.right() <= panel.right() + px(1.),
                    "{at}: a long line scrolls inside the terminal: {terminal:?} in {panel:?}"
                );
                assert!(
                    window.try_find("code-console-earlier").is_none(),
                    "{at}: nothing says earlier output while the newest shows"
                );
                // Shift+Page Up looks back a page.
                aim(window, cx);
                window.click("code-console", cx);
                window.press("shift-pageup", cx);
            })
            .unwrap();
            settle(cx);
            assert_eq!(
                take(&commands, &at),
                CodeCommand::ConsoleScroll {
                    session_id: "t".into(),
                    console: 1,
                    lines: i32::from(PANE_ROWS) - 1
                }
            );
            deliver(
                &events,
                CodeEvent::Console {
                    session_id: "t".into(),
                    console: 1,
                    screen: Some(screen(40, 19)),
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                super::code_workspace::reveal(
                    window,
                    "code-strip-scroll",
                    "code-console-newest",
                    cx,
                );
                let note = window.find("code-console-earlier").bounds();
                let panel = window.find("code-console-panel").bounds();
                assert!(
                    note.right() <= panel.right() + px(1.),
                    "{at}: the note fits its panel"
                );
                window.click("code-console-newest", cx);
            })
            .unwrap();
            settle(cx);
            assert_eq!(
                take(&commands, &at),
                CodeCommand::ConsoleScroll {
                    session_id: "t".into(),
                    console: 1,
                    lines: -i32::MAX
                }
            );
            // The wheel looks back too, where the whole terminal is in view. In a
            // window too short for it the wheel stays with the page, so every row
            // can still be reached.
            let whole = cx
                .update_window(window.into(), |_, window, cx| {
                    aim(window, cx);
                    let strip = window.find("code-strip-scroll").bounds();
                    let terminal = window.find("code-console").bounds();
                    let whole =
                        terminal.top() >= strip.top() && terminal.bottom() <= strip.bottom();
                    window.scroll("code-console", ScrollDelta::Lines(point(0., 3.)), cx);
                    whole
                })
                .unwrap();
            settle(cx);
            let wheel =
                std::iter::from_fn(|| commands.try_recv().ok()).find_map(|command| match command {
                    sovra_core::Command::Code(CodeCommand::ConsoleScroll { lines, .. }) => {
                        Some(lines)
                    }
                    _ => None,
                });
            assert_eq!(wheel, whole.then_some(3), "{at}");
            assert!(
                whole || height < 1000.,
                "{at}: a tall window shows the whole terminal"
            );
            cx.update_window(window.into(), |_, window, cx| {
                aim(window, cx);
                window.click("code-console", cx);
                window.press("l", cx);
            })
            .unwrap();
            settle(cx);
            assert_eq!(
                take(&commands, &at),
                CodeCommand::ConsoleInput {
                    session_id: "t".into(),
                    console: 1,
                    data: "l".into()
                }
            );
            // Another terminal for the same agent, and back to the first.
            cx.update_window(window.into(), |_, window, cx| {
                super::code_workspace::reveal(window, "code-strip-scroll", "code-console-add", cx);
                assert!(
                    window.try_find("code-console-tabs").is_none(),
                    "{at}: one terminal needs no buttons to choose it"
                );
                window.click("code-console-add", cx);
            })
            .unwrap();
            settle(cx);
            let CodeCommand::ConsoleOpen { console, cols, .. } = take(&commands, &at) else {
                panic!("{at}: another terminal was asked for");
            };
            assert_eq!(console, 2, "{at}");
            // It is as wide as the box was measured to be, not a fixed guess.
            // The page's column is capped, so a wide window does not mean a very wide
            // terminal; a narrow one means a narrow terminal.
            assert!(
                (20..=140).contains(&cols) && (width > 700. || cols < 80),
                "{at}: {cols} columns"
            );
            deliver(
                &events,
                CodeEvent::Console {
                    session_id: "t".into(),
                    console: 2,
                    screen: Some(screen(0, 0)),
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                super::code_workspace::reveal(window, "code-strip-scroll", "code-console-tabs", cx);
                let tabs = window.find("code-console-tabs").bounds();
                let panel = window.find("code-console-panel").bounds();
                assert!(
                    tabs.left() >= panel.left() && tabs.right() <= panel.right() + px(1.),
                    "{at}: the terminal buttons fit the panel"
                );
                window.click(("code-console-tab", 1usize), cx);
            })
            .unwrap();
            settle(cx);
            assert!(
                matches!(
                    take(&commands, &at),
                    CodeCommand::ConsoleOpen { console: 1, .. }
                ),
                "{at}: the first terminal shows again"
            );
            cx.update_window(window.into(), |_, window, _| window.remove_window())
                .unwrap();
            settle(cx);
        }
    }
}
