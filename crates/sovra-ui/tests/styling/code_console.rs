//! The Code page's terminal: colours a program asks for, looking back through
//! earlier output, and typing, at the minimum window, a wide one and 200% text,
//! in both themes.

#[path = "code_console/page.rs"]
mod page;

use super::code_workspace::deliver;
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

/// Scrolls the page until the middle of the terminal, where clicks and the wheel
/// land, is in view: the smallest window is too short for the session and its
/// terminal together.
fn aim(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    for _ in 0..200 {
        window.render_frame(cx);
        let area = window.find(AREA).bounds();
        let middle = window.find("code-console").bounds().center().y;
        let missing = if middle < area.top() {
            area.top() - middle + px(4.)
        } else if middle > area.bottom() {
            area.bottom() - middle - px(4.)
        } else {
            return;
        };
        window.scroll(AREA, ScrollDelta::Pixels(point(px(0.), missing)), cx);
    }
    panic!("the terminal could not be brought into view");
}

/// Everything under the top bar: the session, and its terminal at the bottom.
const AREA: &str = "code-session-area";

/// The rows and columns the page last asked the shell to have.
fn asked(commands: &async_channel::Receiver<sovra_core::Command>) -> Option<(u16, u16)> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            sovra_core::Command::Code(
                CodeCommand::ConsoleOpen { rows, cols, .. }
                | CodeCommand::ConsoleResize { rows, cols, .. },
            ) => Some((rows, cols)),
            _ => None,
        })
        .last()
}

fn session() -> CodeSessionSummary {
    CodeSessionSummary {
        feature: None,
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
        surface: sovra_core::code::Surface::Transcript,
    }
}

/// A full screen with colours on it: a test run's green and red, a status bar, and
/// a line as long as the terminal is wide.
fn screen(history: u32, scrolled: u32) -> ConsoleScreen {
    screen_of(PANE_ROWS, history, scrolled)
}

/// Delivers the screen `make` gives for the rows this page has room for, as a shell
/// does once it is told them, and returns those rows.
fn fill(
    window: gpui_kit::AnyWindowHandle,
    commands: &async_channel::Receiver<sovra_core::Command>,
    events: &async_channel::Sender<sovra_core::Event>,
    make: impl Fn(u16) -> ConsoleScreen,
    cx: &mut TestAppContext,
) -> u16 {
    let mut rows = PANE_ROWS;
    while commands.try_recv().is_ok() {}
    for _ in 0..3 {
        deliver(
            events,
            CodeEvent::Console {
                session_id: "t".into(),
                console: 1,
                screen: Some(make(rows)),
            },
            cx,
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .expect("the window is open");
        settle(cx);
        if let Some((told, _)) = asked(commands) {
            rows = told;
        }
    }
    rows
}

fn screen_of(rows_shown: u16, history: u32, scrolled: u32) -> ConsoleScreen {
    let plain = ConsoleStyle::default();
    let ink = |index| ConsoleStyle {
        fg: ConsoleColor::Indexed(index),
        ..plain
    };
    let mut rows = vec![String::new(); usize::from(rows_shown)];
    let mut styles = vec![Vec::new(); usize::from(rows_shown)];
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
    rows[usize::from(rows_shown) - 1] = "$ ".into();
    ConsoleScreen {
        rows,
        styles,
        history,
        scrolled,
        cursor: (scrolled == 0).then_some((rows_shown - 1, 2)),
        cols: 120,
        title: String::new(),
        shell: String::new(),
        application_cursor: false,
        bracketed_paste: false,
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
                window.click("code-terminal-tab", cx);
            })
            .unwrap();
            settle(cx);
            assert!(
                matches!(take(&commands, &at), CodeCommand::ConsoleOpen { .. }),
                "{at}: the terminal was asked for"
            );
            let rows = fill(
                window.into(),
                &commands,
                &events,
                |rows| screen_of(rows, 40, 0),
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
                    lines: i32::from(rows) - 1
                }
            );
            deliver(
                &events,
                CodeEvent::Console {
                    session_id: "t".into(),
                    console: 1,
                    screen: Some(screen_of(rows, 40, 19)),
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                super::code_workspace::reveal(window, AREA, "code-console-newest", cx);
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
                    let strip = window.find(AREA).bounds();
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
                super::code_workspace::reveal(window, AREA, "code-console-add", cx);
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
            // It has the width of the page: a narrow window means a narrow terminal.
            assert!(
                (20..=400).contains(&cols) && (width > 700. || cols < 80),
                "{at}: {cols} columns"
            );
            deliver(
                &events,
                CodeEvent::Console {
                    session_id: "t".into(),
                    console: 2,
                    screen: Some(screen_of(rows, 0, 0)),
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                super::code_workspace::reveal(window, AREA, "code-console-tabs", cx);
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

/// A window on Code with its shell, and one agent open unless `empty`.
fn desk(
    cx: &mut TestAppContext,
    empty: bool,
) -> (
    gpui_kit::AnyWindowHandle,
    gpui_kit::Entity<Shell>,
    async_channel::Receiver<sovra_core::Command>,
    async_channel::Sender<sovra_core::Event>,
) {
    desk_of(cx, empty, (1280., 820.))
}

fn desk_of(
    cx: &mut TestAppContext,
    empty: bool,
    (width, height): (f32, f32),
) -> (
    gpui_kit::AnyWindowHandle,
    gpui_kit::Entity<Shell>,
    async_channel::Receiver<sovra_core::Command>,
    async_channel::Sender<sovra_core::Event>,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut held = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Code, cx);
            shell
        });
        held = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    deliver(
        &events,
        CodeEvent::Loaded {
            sessions: Vec::new(),
            sandboxed: false,
        },
        cx,
    );
    if !empty {
        deliver(&events, CodeEvent::Opened(session()), cx);
    }
    while commands.try_recv().is_ok() {}
    (
        window.into(),
        held.expect("the window made its shell"),
        commands,
        events,
    )
}

fn opened(commands: &async_channel::Receiver<sovra_core::Command>) -> bool {
    std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
        matches!(
            command,
            sovra_core::Command::Code(CodeCommand::ConsoleOpen { console: 1, .. })
        )
    })
}

#[gpui_kit::test]
fn the_terminal_opens_by_its_shortcut_and_from_its_skills_card(cx: &mut TestAppContext) {
    for shortcut in ["/code-terminal", "/project-terminal", "/code-shell"] {
        let (window, shell, commands, _events) = desk(cx, false);
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.select_tab(NavTab::Chat, cx);
                shell.fill_composer_draft(shortcut, window, cx);
                // A bare slash command opens its local help & capabilities card in Chat.
                shell.submit_composer(window, cx);
            });
            window.render_frame(cx);
            assert!(window.find("chat-skill-help").visible());
            window.click("help-open-action", cx);
        })
        .unwrap();
        settle(cx);
        cx.update_window(window, |_, window, cx| {
            for _ in 0..3 {
                window.render_frame(cx);
            }
            assert_eq!(
                shell.read(cx).workspace().active_tab,
                NavTab::Code,
                "{shortcut} opens Code"
            );
            assert!(
                window.try_find("code-console-panel").is_some(),
                "{shortcut} shows the terminal under the session"
            );
        })
        .unwrap();
        settle(cx);
        assert!(opened(&commands), "{shortcut} starts the shell");
        cx.update_window(window, |_, window, _| window.remove_window())
            .unwrap();
        settle(cx);
    }
    // The same from the Skills page: find the card, Try in chat, send.
    let skill = sovra_core::skills::builtin_skills()
        .into_iter()
        .find(|skill| skill.name == "code-terminal")
        .expect("the skill is in the catalogue");
    let (window, shell, commands, _events) = desk_of(cx, false, (2560., 1440.));
    cx.update_window(window, |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
        window.render_frame(cx);
        window.click("skill-search", cx);
        window.input("terminal in your project", cx);
        window.render_frame(cx);
        let index = super::skills_example::card_index(window, &skill);
        window.click(("skill-use", index), cx);
        window.render_frame(cx);
        if shell.read(cx).workspace().active_tab == NavTab::Chat {
            shell.update(cx, |shell, cx| {
                shell.submit_composer(window, cx);
            });
            window.render_frame(cx);
            assert!(window.find("chat-skill-help").visible());
            window.click("help-open-action", cx);
        }
    })
    .unwrap();
    settle(cx);
    cx.update_window(window, |_, window, cx| {
        for _ in 0..3 {
            window.render_frame(cx);
        }
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Code);
        assert!(window.try_find("code-console-panel").is_some());
    })
    .unwrap();
    settle(cx);
    assert!(opened(&commands), "the card starts the shell");
}

#[gpui_kit::test]
fn the_terminal_shortcut_says_what_to_do_when_no_project_is_open(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = desk(cx, true);
    cx.update_window(window, |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.select_tab(NavTab::Chat, cx);
            shell.fill_composer_draft("/code-terminal", window, cx);
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
        assert!(window.find("chat-skill-help").visible());
        window.click("help-open-action", cx);
    })
    .unwrap();
    settle(cx);
    // Arriving on Code asks for its projects again; there are still none.
    deliver(
        &events,
        CodeEvent::Loaded {
            sessions: Vec::new(),
            sandboxed: false,
        },
        cx,
    );
    cx.update_window(window, |_, window, cx| {
        for _ in 0..3 {
            window.render_frame(cx);
        }
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Code);
        assert!(
            window.try_find("code-console-panel").is_none(),
            "no terminal without a folder to start it in"
        );
        assert!(window.find("code-terminal-new-project").visible());
        assert_eq!(
            window.find("code-terminal-empty").label(),
            Some("Open a project to use the terminal in its folder."),
            "the page says what to do"
        );
    })
    .unwrap();
    settle(cx);
    assert!(!opened(&commands));
}

#[gpui_kit::test]
fn function_keys_editor_arrows_and_a_marked_paste_reach_the_shell(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = desk(cx, false);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("code-terminal-tab", cx);
    })
    .unwrap();
    settle(cx);
    // An editor is running: it asked for its own arrow keys and for pastes to be marked.
    let mut editing = screen(0, 0);
    editing.application_cursor = true;
    editing.bracketed_paste = true;
    deliver(
        &events,
        CodeEvent::Console {
            session_id: "t".into(),
            console: 1,
            screen: Some(editing),
        },
        cx,
    );
    while commands.try_recv().is_ok() {}
    let typed = |cx: &mut TestAppContext, key: &'static str| {
        cx.update_window(window, |_, window, cx| {
            aim(window, cx);
            window.click("code-console", cx);
            window.press(key, cx);
        })
        .unwrap();
        settle(cx);
        match take(&commands, key) {
            CodeCommand::ConsoleInput { data, .. } => data,
            other => panic!("{key}: {other:?}"),
        }
    };
    assert_eq!(typed(cx, "f5"), "\u{1b}[15~");
    assert_eq!(typed(cx, "up"), "\u{1b}OA");
    cx.update(|cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
            "cargo test\nrm -rf target\n".to_owned(),
        ));
    });
    assert_eq!(
        typed(cx, "ctrl-shift-v"),
        "\u{1b}[200~cargo test\rrm -rf target\r\u{1b}[201~"
    );
}

/// Esc, Tab and Shift+Tab belong to the program while the terminal has the
/// keyboard: a coding program stops, completes and changes mode with them. They
/// must not close the terminal, move to the next control or change the mode here.
#[gpui_kit::test]
fn escape_tab_and_shifted_keys_reach_the_program_in_the_terminal(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = desk(cx, false);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("code-terminal-tab", cx);
    })
    .unwrap();
    settle(cx);
    deliver(
        &events,
        CodeEvent::Console {
            session_id: "t".into(),
            console: 1,
            screen: Some(screen(0, 0)),
        },
        cx,
    );
    while commands.try_recv().is_ok() {}
    let typed = |cx: &mut TestAppContext, key: &'static str| {
        cx.update_window(window, |_, window, cx| {
            aim(window, cx);
            window.click("code-console", cx);
            window.press(key, cx);
        })
        .unwrap();
        settle(cx);
        let seen: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert!(
            !seen.iter().any(|command| matches!(
                command,
                sovra_core::Command::Code(CodeCommand::SetMode { .. })
            )),
            "{key} changed how much the helper asks: {seen:?}"
        );
        seen.iter()
            .find_map(|command| match command {
                sovra_core::Command::Code(CodeCommand::ConsoleInput { data, .. }) => {
                    Some(data.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{key}: nothing reached the program among {seen:?}"))
    };
    assert_eq!(typed(cx, "escape"), "\u{1b}");
    assert_eq!(typed(cx, "tab"), "\t");
    assert_eq!(typed(cx, "shift-tab"), "\u{1b}[Z");
    assert_eq!(typed(cx, "shift-enter"), "\u{1b}\r");
    assert_eq!(typed(cx, "shift-left"), "\u{1b}[1;2D");
}

#[gpui_kit::test]
fn text_dragged_over_in_the_terminal_is_selected_and_copied(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = desk(cx, false);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("code-terminal-tab", cx);
    })
    .unwrap();
    settle(cx);
    let words = |rows| {
        let mut shown = screen_of(rows, 0, 0);
        shown.rows[4] = "alpha beta".into();
        shown.rows[5] = "gamma".into();
        shown
    };
    let rows = fill(window, &commands, &events, words, cx);
    let mut shown = words(rows);
    // The middle of a row, by its number, at the box's left edge or its right:
    // a point in the box's own margin counts as the nearest character.
    let spot = |window: &gpui_kit::Window, row: f32, right: bool| {
        let bounds = window.find("code-console").bounds();
        let line = bounds.size.height / f32::from(rows);
        point(
            if right {
                bounds.right() - px(1.)
            } else {
                bounds.left() + px(1.)
            },
            bounds.top() + line * (row + 0.5),
        )
    };
    cx.update_window(window, |_, window, cx| {
        aim(window, cx);
        assert!(
            window.try_find("code-console-selected").is_none(),
            "nothing is selected to begin with"
        );
        // A plain click gives the terminal the keyboard and selects nothing.
        window.click("code-console", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-console-selected").is_none());
        let (from, to) = (spot(window, 4., false), spot(window, 5., true));
        window.drag(from, to, cx);
        window.render_frame(cx);
        assert!(
            window
                .find("code-console-selected")
                .label()
                .is_some_and(|label| label.starts_with("Text selected.")),
            "the terminal says text is selected and how to copy it"
        );
    })
    .unwrap();
    settle(cx);
    while commands.try_recv().is_ok() {}
    // The copy shortcut copies; it does not send Ctrl+C to the program.
    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("old".into())));
    cx.update_window(window, |_, window, cx| {
        window.press("ctrl-shift-c", cx);
        window.render_frame(cx);
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("alpha beta\ngamma")
        );
        assert_eq!(
            window.find("code-console-selected").label(),
            Some("Copied. Paste it anywhere.")
        );
    })
    .unwrap();
    settle(cx);
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).all(|command| !matches!(
            command,
            sovra_core::Command::Code(CodeCommand::ConsoleInput { .. })
        )),
        "copying sends nothing to the shell"
    );
    // The button copies too, for someone who does not know the shortcut.
    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("old".into())));
    cx.update_window(window, |_, window, cx| {
        let (from, to) = (spot(window, 5., false), spot(window, 5., true));
        window.drag(from, to, cx);
        window.render_frame(cx);
        window.click("code-console-copy", cx);
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("gamma")
        );
    })
    .unwrap();
    settle(cx);
    // New output moves the words: the selection of the old screen ends.
    shown.rows[6] = "delta".into();
    deliver(
        &events,
        CodeEvent::Console {
            session_id: "t".into(),
            console: 1,
            screen: Some(shown),
        },
        cx,
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        assert!(window.try_find("code-console-selected").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_terminal_stands_under_the_session_at_every_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [
        (640., 420., 100),
        (1280., 820., 100),
        (2560., 1440., 100),
        (1280., 820., 200),
        (640., 420., 200),
    ] {
        let (window, _shell, commands, events) = desk_of(cx, false, (width, height));
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        let at = format!("{width}x{height} at {scale}%");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("code-terminal-tab", cx);
            window.render_frame(cx);
        })
        .unwrap();
        settle(cx);
        fill(window, &commands, &events, |rows| screen_of(rows, 0, 0), cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let area = window.find(AREA).bounds();
            let box_ = window.find("code-composer").bounds();
            let panel = window.find("code-console-panel").bounds();
            assert!(
                box_.bottom() <= panel.top() + px(1.),
                "{at}: under the message box, never over it: {box_:?}, {panel:?}"
            );
            assert!(
                panel.size.width >= area.size.width - px(2.),
                "{at}: across the whole page"
            );
            assert!(
                window.find("code-workspace-scroll").visible(),
                "{at}: the conversation stays"
            );
            if scale == 100 {
                assert!(
                    panel.bottom() <= area.bottom() + px(1.),
                    "{at}: both fit without scrolling"
                );
                let send = window.find("code-send").bounds();
                assert!(
                    send.top() >= box_.top() && send.bottom() <= box_.bottom(),
                    "{at}: Send stays in view: {send:?} in {box_:?}"
                );
            }
            // Down to the last row, where the prompt is.
            aim(window, cx);
            window.scroll(AREA, ScrollDelta::Pixels(point(px(0.), px(-10_000.))), cx);
            window.render_frame(cx);
            let area = window.find(AREA).bounds();
            let terminal = window.find("code-console").bounds();
            assert!(
                terminal.bottom() <= area.bottom() + px(1.),
                "{at}: the prompt row can be reached: {terminal:?} in {area:?}"
            );
            // Hidden and shown again, the shell is not asked to start twice.
            window.click("code-terminal-tab", cx);
            window.render_frame(cx);
            assert!(window.try_find("code-console-panel").is_none(), "{at}");
        })
        .unwrap();
        cx.update_window(window, |_, window, _| window.remove_window())
            .unwrap();
        settle(cx);
    }
    cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(100), cx));
}

/// However long the draft and however tall the terminal, **Send** is above it.
#[gpui_kit::test]
fn a_long_draft_keeps_send_above_a_tall_terminal(cx: &mut TestAppContext) {
    for (width, height) in [(640., 420.), (1280., 820.), (1700., 1000.), (2560., 1440.)] {
        let (window, _shell, _commands, _events) = desk_of(cx, false, (width, height));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("code-draft", cx);
            for _ in 0..12 {
                window.input("one more line of the request", cx);
                window.press("shift-enter", cx);
            }
            window.click("code-terminal-tab", cx);
            window.render_frame(cx);
        })
        .unwrap();
        settle(cx);
        for (moved, dragged) in [(0., false), (-120., false), (-900., false), (0., true)] {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                if moved != 0. {
                    let grip = window.find("code-edge-terminal").bounds().center();
                    window.drag(grip, point(grip.x, grip.y + px(moved)), cx);
                }
                if dragged {
                    let edge = window.find("code-composer-resize").bounds().center();
                    window.drag(edge, point(edge.x, edge.y - px(400.)), cx);
                }
            })
            .unwrap();
            settle(cx);
            cx.update_window(window, |_, window, cx| {
                // The box follows the room measured in the frame before.
                window.render_frame(cx);
                window.render_frame(cx);
                window.render_frame(cx);
                let at = format!("{width}x{height}, moved {moved}, box dragged {dragged}");
                let box_ = window.find("code-composer").bounds();
                let send = window.find("code-send").bounds();
                let panel = window.find("code-console-panel").bounds();
                assert!(
                    send.top() >= box_.top() && send.bottom() <= box_.bottom(),
                    "{at}: Send is in view: {send:?} in {box_:?}"
                );
                assert!(
                    box_.bottom() <= panel.top() + px(1.),
                    "{at}: above the terminal: {box_:?}, {panel:?}"
                );
            })
            .unwrap();
        }
        cx.update_window(window, |_, window, _| window.remove_window())
            .unwrap();
        settle(cx);
    }
}

#[gpui_kit::test]
fn dragging_the_terminals_edge_gives_the_shell_more_rows(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = desk(cx, false);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("code-terminal-tab", cx);
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    settle(cx);
    let before = fill(window, &commands, &events, |rows| screen_of(rows, 0, 0), cx);
    let tall = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let tall = window.find("code-console-panel").bounds().size.height;
            let grip = window.find("code-edge-terminal").bounds().center();
            window.drag(grip, point(grip.x, grip.y - px(120.)), cx);
            window.render_frame(cx);
            window.render_frame(cx);
            tall
        })
        .unwrap();
    settle(cx);
    let saved: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(
        saved.iter().any(|command| matches!(
            command,
            sovra_core::Command::Models(sovra_core::models::ModelCommand::SetCodePanes { .. })
        )),
        "the size is kept"
    );
    let rows = saved
        .iter()
        .rev()
        .find_map(|command| match command {
            sovra_core::Command::Code(CodeCommand::ConsoleResize { rows, .. }) => Some(*rows),
            _ => None,
        })
        .expect("the shell is told its new rows");
    assert!(rows > before + 3, "{before} rows became {rows}");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let now = window.find("code-console-panel").bounds().size.height;
        assert!(
            (now - tall - px(120.)).abs() < px(3.),
            "{tall:?} became {now:?}"
        );
        // A double click goes back to the usual size.
        window.double_click("code-edge-terminal", cx);
        window.render_frame(cx);
        assert!((window.find("code-console-panel").bounds().size.height - tall).abs() < px(3.));
    })
    .unwrap();
}
