//! A project's page beside the conversation: what Run says and sends, where the pane
//! goes at each size, and every state it shows. A test's window can hold no web page,
//! so the page itself is checked live (docs/code-tab.md).

use super::code_workspace::{deliver, reveal, take};
use super::knowledge_profile::settle;
use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, AppContext as _, Entity, TestAppContext, Window, WindowHandle, point, px, size,
};
use sovra_core::{
    Command, Event, NavTab,
    code::{
        CodeCommand, CodeEvent, CodeSessionSummary, FolderEntry, PermissionMode,
        live_output::{
            Failure, LiveCommand, LiveOutput, LivePhase, LiveRun, PageAddress, RunPlan, ScriptPlan,
            StartedBy, Stopped,
        },
    },
    models::InterfaceScale,
};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

const AT: [(f32, f32, u16); 4] = [
    (640., 420., 100),
    (1280., 800., 100),
    (2560., 1440., 100),
    (640., 420., 200),
];

struct Desk {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
}

impl Desk {
    fn frame<T>(
        &self,
        cx: &mut TestAppContext,
        look: impl FnOnce(&mut Window, &mut App) -> T,
    ) -> T {
        settle(cx);
        cx.update_window(self.window.into(), |_, window, cx| {
            // The panes measure themselves in the first frame and settle in the next.
            window.render_frame(cx);
            window.render_frame(cx);
            look(window, cx)
        })
        .expect("the window is open")
    }

    fn live(&self, live: LiveOutput, cx: &mut TestAppContext) {
        deliver(
            &self.events,
            CodeEvent::LiveOutput {
                session_id: "t".into(),
                live,
            },
            cx,
        );
    }

    /// The page came up by itself where it fits beside the conversation, and is one
    /// press away where it does not.
    fn see(&self, cx: &mut TestAppContext) {
        self.frame(cx, |window, cx| {
            if window.try_find("live-pane").is_none() {
                window.click("code-live-open", cx);
            }
        });
    }

    fn quiet(&self) {
        while self.commands.try_recv().is_ok() {}
    }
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

fn desk(cx: &mut TestAppContext, at: (f32, f32, u16), theme: ThemeMode) -> Desk {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        design::set_interface_scale(InterfaceScale::from_percent(at.2), cx);
        Theme::change(theme, None, cx);
    });
    let mut opened = None;
    let window = cx.open_window(size(px(at.0), px(at.1)), |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Code, cx);
            shell
        });
        opened = Some(shell.clone());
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
    deliver(&events, CodeEvent::Opened(session()), cx);
    deliver(
        &events,
        CodeEvent::Folder {
            session_id: "t".into(),
            path: String::new(),
            entries: vec![FolderEntry {
                path: "package.json".into(),
                is_folder: false,
            }],
            truncated: false,
        },
        cx,
    );
    let desk = Desk {
        window,
        shell: opened.expect("the window holds the shell"),
        commands,
        events,
    };
    settle(cx);
    desk.quiet();
    desk
}

fn plan() -> RunPlan {
    RunPlan::Script(ScriptPlan {
        command: "npm run dev".into(),
        script: "vite".into(),
        installs: false,
    })
}

fn run(number: u64, phase: LivePhase) -> LiveOutput {
    LiveOutput {
        plan: Some(plan()),
        run: Some(LiveRun {
            number,
            started_by: StartedBy::Sovra,
            command: Some("npm run dev".into()),
            console: Some(1),
            phase,
        }),
    }
}

fn running() -> LivePhase {
    LivePhase::Running {
        address: PageAddress::parse("http://localhost:5173/").expect("an address"),
    }
}

/// Whatever the pane shows stays inside it.
fn inside(window: &Window, id: &'static str, at: &str) {
    let pane = window.find("live-pane").bounds();
    let part = window.find(id).bounds();
    assert!(
        part.left() >= pane.left() - px(1.) && part.right() <= pane.right() + px(1.),
        "{at}: {id} leaves the pane: {part:?} in {pane:?}"
    );
}

#[gpui_kit::test]
fn run_names_its_command_starts_it_and_opens_the_pane(cx: &mut TestAppContext) {
    for at in AT {
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            let name = format!("{at:?} {theme:?}");
            let desk = desk(cx, at, theme);
            desk.live(
                LiveOutput {
                    plan: Some(plan()),
                    run: None,
                },
                cx,
            );
            desk.frame(cx, |window, cx| {
                // The phone finds this button by the end of its name.
                let label = window.find("code-run").label().unwrap().to_owned();
                assert_eq!(label, "Run (npm run dev) this project", "{name}");
                assert!(window.try_find("live-pane").is_none(), "{name}");
                window.click("code-run", cx);
            });
            settle(cx);
            let CodeCommand::Live(LiveCommand::Start {
                session_id,
                plan: sent,
                ..
            }) = take(&desk.commands)
            else {
                panic!("{name}: Run starts the project");
            };
            assert_eq!((session_id.as_str(), sent), ("t", plan()), "{name}");
            // Before the runtime answers there is something to see already.
            desk.frame(cx, |window, _| {
                assert_eq!(
                    window.find("live-status").label(),
                    Some("Starting…"),
                    "{name}"
                );
            });
            desk.live(
                run(
                    1,
                    LivePhase::Starting {
                        last_line: "vite v7.1.2 building".into(),
                        slow: false,
                    },
                ),
                cx,
            );
            let wide = desk.frame(cx, |window, cx| {
                assert_eq!(
                    window.find("live-last-line").label(),
                    Some("vite v7.1.2 building"),
                    "{name}"
                );
                for id in ["live-toolbar", "live-heading", "live-body", "live-stop"] {
                    inside(window, id, &name);
                }
                let beside = window.try_find("live-back").is_none();
                window.press("escape", cx);
                beside
            });
            // Beside the conversation nothing is covered, so Esc leaves the pane be.
            desk.frame(cx, |window, _| {
                assert_eq!(window.try_find("live-pane").is_some(), wide, "{name}");
                assert!(
                    window.try_find("code-workspace-scroll").is_some(),
                    "{name}: the conversation shows"
                );
            });
        }
    }
}

#[gpui_kit::test]
fn the_page_has_its_controls_at_every_size(cx: &mut TestAppContext) {
    for at in AT {
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            let name = format!("{at:?} {theme:?}");
            let desk = desk(cx, at, theme);
            desk.live(run(1, running()), cx);
            if at.0 > 1000. {
                // It fits beside the conversation, so it is there. Closed, it leaves a
                // line to come back by.
                desk.frame(cx, |window, cx| window.click("live-close", cx));
            }
            // Nothing jumps in front of somebody who is reading.
            desk.frame(cx, |window, cx| {
                assert!(window.try_find("live-pane").is_none(), "{name}");
                reveal(window, "code-workspace-scroll", "code-live-see", cx);
                assert_eq!(
                    window.find("code-live-note-text").label(),
                    Some("Your project is running at localhost:5173."),
                    "{name}"
                );
                window.click("code-live-see", cx);
            });
            let (docked, whole) = desk.frame(cx, |window, _| {
                assert_eq!(
                    window.find("live-heading").label(),
                    Some("localhost:5173"),
                    "{name}"
                );
                for id in [
                    "live-toolbar",
                    "live-reload",
                    "live-browser",
                    "live-stop",
                    "live-body",
                    "live-page",
                ] {
                    inside(window, id, &name);
                    assert!(window.find(id).visible(), "{name}: {id}");
                }
                let row = |id: &'static str| window.find(id).bounds().center().y;
                assert!(
                    (row("live-stop") - row("live-reload")).abs() < px(1.),
                    "{name}: its buttons share a row, which leaves the page the height"
                );
                let page = window.find("live-page").bounds();
                assert!(
                    page.size.height > px(40.),
                    "{name}: room for the page {page:?}"
                );
                let docked = window.try_find("live-back").is_none();
                assert_eq!(
                    docked,
                    window.try_find("code-workspace-scroll").is_some(),
                    "{name}: beside the conversation, or instead of it"
                );
                (docked, window.find("live-pane").bounds().size.width)
            });
            assert_eq!(docked, at.0 > 1000., "{name}");
            desk.quiet();
            if docked {
                desk.frame(cx, |window, cx| {
                    let chat = window.find("code-workspace-scroll").bounds().size.width;
                    let least = window.rem_size() * 20.;
                    assert!(
                        chat >= least && whole >= least,
                        "{name}: {chat:?} {whole:?}"
                    );
                    window.click("live-full", cx);
                });
                desk.frame(cx, |window, cx| {
                    assert!(window.try_find("code-workspace-scroll").is_none(), "{name}");
                    assert!(
                        window.find("live-pane").bounds().size.width > whole,
                        "{name}"
                    );
                    window.press("escape", cx);
                });
                desk.frame(cx, |window, cx| {
                    assert!(window.try_find("code-workspace-scroll").is_some(), "{name}");
                    assert!(window.try_find("live-pane").is_some(), "{name}");
                    window.click("live-close", cx);
                });
            } else {
                desk.frame(cx, |window, cx| {
                    inside(window, "live-back", &name);
                    window.click("live-back", cx);
                });
            }
            desk.frame(cx, |window, cx| {
                assert!(window.try_find("live-pane").is_none(), "{name}");
                assert!(window.try_find("code-workspace-scroll").is_some(), "{name}");
                assert!(
                    desk.commands.try_recv().is_err(),
                    "{name}: closing the pane stops nothing"
                );
                // The top bar leads back to it.
                window.click("code-live-open", cx);
            });
            desk.frame(cx, |window, cx| {
                assert!(window.try_find("live-pane").is_some(), "{name}");
                window.click("live-stop", cx);
            });
            assert_eq!(
                take(&desk.commands),
                CodeCommand::Live(LiveCommand::Stop {
                    session_id: "t".into()
                }),
                "{name}"
            );
        }
    }
}

#[gpui_kit::test]
fn a_failure_says_why_and_fills_the_box_without_sending(cx: &mut TestAppContext) {
    for at in AT {
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            let name = format!("{at:?} {theme:?}");
            let desk = desk(cx, at, theme);
            desk.live(
                run(
                    1,
                    LivePhase::Failed(Failure {
                        reason: "Something it needs is missing.".into(),
                        lines: vec!["Error: Cannot find module 'vite'".into()],
                    }),
                ),
                cx,
            );
            desk.frame(cx, |window, cx| {
                reveal(window, "code-workspace-scroll", "code-live-see", cx);
                window.click("code-live-see", cx);
            });
            desk.quiet();
            desk.frame(cx, |window, cx| {
                assert_eq!(
                    window.find("live-failed").label(),
                    Some("Your project didn't start. Something it needs is missing."),
                    "{name}"
                );
                for id in ["live-lines", "live-start", "live-terminal", "live-ask"] {
                    reveal(window, "live-message", id, cx);
                }
                window.click("live-ask", cx);
            });
            desk.frame(cx, |window, _| {
                assert!(window.find("code-composer").visible(), "{name}");
            });
            let sent: Vec<_> = std::iter::from_fn(|| desk.commands.try_recv().ok()).collect();
            assert!(
                sent.iter().any(|command| matches!(
                    command,
                    Command::Code(CodeCommand::SaveDraft { draft, .. })
                        if draft.contains("Cannot find module 'vite'")
                )),
                "{name}: the box holds what happened: {sent:?}"
            );
            assert!(
                !sent.iter().any(|command| matches!(
                    command,
                    Command::Code(CodeCommand::Send { .. } | CodeCommand::Live(_))
                )),
                "{name}: the person sends it, not the button"
            );
        }
    }
}

#[gpui_kit::test]
fn a_stopped_project_can_be_started_again(cx: &mut TestAppContext) {
    let desk = desk(cx, AT[0], ThemeMode::Light);
    desk.live(run(1, running()), cx);
    desk.frame(cx, |window, cx| window.click("code-live-open", cx));
    desk.live(
        run(
            1,
            LivePhase::Stopped {
                why: Stopped::ByPerson,
            },
        ),
        cx,
    );
    desk.quiet();
    desk.frame(cx, |window, cx| {
        assert!(window.try_find("live-page").is_none());
        assert_eq!(
            window.find("live-stopped").label(),
            Some("Your project is stopped.")
        );
        // Read before pressed, here as on Run.
        reveal(window, "live-message", "live-command", cx);
        assert_eq!(window.find("live-command").label(), Some("npm run dev"));
        reveal(window, "live-message", "live-start", cx);
        window.click("live-start", cx);
    });
    assert!(matches!(
        take(&desk.commands),
        CodeCommand::Live(LiveCommand::Start { .. })
    ));
}

#[gpui_kit::test]
fn a_page_somebody_else_started_has_no_stop(cx: &mut TestAppContext) {
    let desk = desk(cx, AT[1], ThemeMode::Dark);
    let mut live = run(1, running());
    if let Some(run) = &mut live.run {
        run.started_by = StartedBy::Someone;
        run.command = None;
        run.console = None;
    }
    desk.live(live, cx);
    desk.see(cx);
    desk.frame(cx, |window, _| {
        assert!(window.try_find("live-reload").is_some());
        assert!(window.try_find("live-stop").is_none());
    });
}

/// Files, More and the terminal always show when they are pressed: the pane makes room.
#[gpui_kit::test]
fn what_is_opened_next_is_never_behind_the_pane(cx: &mut TestAppContext) {
    for at in AT {
        let desk = desk(cx, at, ThemeMode::Light);
        desk.live(run(1, running()), cx);
        desk.see(cx);
        desk.frame(cx, |window, cx| {
            assert!(window.try_find("live-pane").is_some(), "{at:?}");
            window.click("code-more", cx);
        });
        desk.frame(cx, |window, _| {
            assert!(window.try_find("code-more-panel").is_some(), "{at:?}");
        });
    }
}

/// Run, and what takes its place, is never left on a row of its own.
#[gpui_kit::test]
fn the_top_bar_keeps_the_projects_buttons_together(cx: &mut TestAppContext) {
    let mut apart = Vec::new();
    for width in [
        640., 760., 890., 1000., 1070., 1130., 1180., 1220., 1240., 1280., 1340., 1420., 1460.,
        1500., 1580., 1640., 1700., 1800., 2560.,
    ] {
        for started in [false, true] {
            let desk = desk(cx, (width, 800., 100), ThemeMode::Dark);
            if started {
                desk.live(run(1, running()), cx);
                deliver(
                    &desk.events,
                    CodeEvent::Opened(CodeSessionSummary {
                        folder: "/projects/the-allotment-society-membership-and-seed-swap".into(),
                        ..session()
                    }),
                    cx,
                );
            }
            desk.frame(cx, |window, _| {
                let at = |id: &'static str| window.find(id).bounds().center().y;
                let name = window.find("code-project-path").label().map(str::to_owned);
                assert_eq!(
                    name.is_some_and(|name| name.contains("allotment")),
                    started,
                    "the long name is on show"
                );
                let run = at(if started {
                    "code-live-open"
                } else {
                    "code-run"
                });
                let first = at("code-toggle-sessions");
                for (id, row) in [
                    ("code-toggle-files", run),
                    ("code-project-path", run),
                    ("code-more", run),
                    ("code-agents-open", first),
                    ("code-git-map", first),
                    ("code-terminal-tab", first),
                ] {
                    if (at(id) - row).abs() > px(1.) {
                        let wide = |id: &'static str| window.find(id).bounds().size.width;
                        apart.push(format!(
                            "{width}, started {started}: {id}, {:?} wide beside {:?}",
                            wide(id),
                            wide(if started {
                                "code-live-open"
                            } else {
                                "code-run"
                            }),
                        ));
                    }
                }
                // Two rows only where one does not hold them.
                if width >= 1280. && (run - first).abs() > px(1.) {
                    apart.push(format!("{width}, started {started}: two rows"));
                }
            });
        }
    }
    assert!(apart.is_empty(), "{apart:#?}");
}

/// Beside the conversation the page has half of the room, and an edge to change that.
#[gpui_kit::test]
fn the_pages_edge_is_dragged_and_its_size_is_kept(cx: &mut TestAppContext) {
    for at in [AT[1], AT[2]] {
        let desk = desk(cx, at, ThemeMode::Dark);
        desk.live(run(1, running()), cx);
        desk.see(cx);
        desk.quiet();
        let usual = desk.frame(cx, |window, cx| {
            let pane = window.find("live-pane").bounds();
            let chat = window.find("code-workspace-scroll").bounds();
            assert!(chat.right() <= pane.left() + px(1.), "{at:?}: side by side");
            assert!(
                chat.size.width >= pane.size.width * 0.6,
                "{at:?}: about half each: {chat:?}, {pane:?}"
            );
            let grip = window.find("code-edge-live").bounds().center();
            window.drag(grip, point(grip.x - px(80.), grip.y), cx);
            pane.size.width
        });
        let wider = desk.frame(cx, |window, _| window.find("live-pane").bounds().size.width);
        assert!(
            (wider - usual - px(80.)).abs() <= px(2.),
            "{at:?}: {usual} then {wider}"
        );
        assert!(
            std::iter::from_fn(|| desk.commands.try_recv().ok()).any(|command| matches!(
                command,
                Command::Models(sovra_core::models::ModelCommand::SetCodePanes { .. })
            )),
            "{at:?}: the size is kept"
        );
    }
}

/// The terminal stays at the bottom under both, and the page, which the system draws
/// over everything, leaves the terminal's edge free to be dragged.
#[gpui_kit::test]
fn the_terminal_stands_under_the_page(cx: &mut TestAppContext) {
    for at in AT {
        let desk = desk(cx, at, ThemeMode::Light);
        desk.live(run(1, running()), cx);
        desk.see(cx);
        desk.frame(cx, |window, cx| window.click("code-terminal-tab", cx));
        desk.frame(cx, |window, _| {
            let body = window.find("live-body").bounds();
            let panel = window.find("code-console-panel").bounds();
            let grip = window.find("code-edge-terminal").bounds();
            assert!(body.bottom() <= panel.top() + px(1.), "{at:?}");
            assert!(
                body.bottom() <= grip.center().y,
                "{at:?}: the edge can be grabbed: {body:?}, {grip:?}"
            );
        });
        // With room for both, the page and then the terminal go one at a time. Esc
        // belongs to the program while the terminal has the keyboard, so the
        // terminal goes by its own button.
        if at.0 > 1000. {
            desk.frame(cx, |window, cx| window.press("escape", cx));
            desk.frame(cx, |window, _| {
                assert!(window.try_find("code-console-panel").is_some(), "{at:?}");
            });
            desk.frame(cx, |window, cx| window.click("code-console-hide", cx));
            desk.frame(cx, |window, _| {
                assert!(window.try_find("code-console-panel").is_none(), "{at:?}");
                assert!(window.try_find("live-pane").is_some(), "{at:?}");
            });
        }
    }
}

/// A page a helper, or the person in a terminal, started at `address`.
fn found(number: u64, address: &str) -> LiveOutput {
    LiveOutput {
        plan: Some(plan()),
        run: Some(LiveRun {
            number,
            started_by: StartedBy::Someone,
            command: None,
            console: None,
            phase: LivePhase::Running {
                address: PageAddress::parse(address).expect("an address"),
            },
        }),
    }
}

const HERE: &str = "http://localhost:5173/";

fn open(desk: &Desk, cx: &mut TestAppContext) -> bool {
    desk.frame(cx, |window, _| window.try_find("live-pane").is_some())
}

#[gpui_kit::test]
fn a_page_comes_up_by_itself_only_beside_the_conversation(cx: &mut TestAppContext) {
    for at in AT {
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            let name = format!("{at:?} {theme:?}");
            let desk = desk(cx, at, theme);
            desk.frame(cx, |window, cx| {
                reveal(window, "code-composer", "code-draft", cx);
                window.click("code-draft", cx);
            });
            desk.live(found(1, HERE), cx);
            let wide = at.0 > 1000.;
            desk.frame(cx, |window, cx| {
                assert_eq!(window.try_find("live-page").is_some(), wide, "{name}");
                assert_eq!(window.try_find("code-live-note").is_none(), wide, "{name}");
                assert!(window.try_find("code-workspace-scroll").is_some(), "{name}");
                // Whoever was typing goes on typing.
                window.input("still here", cx);
            });
            settle(cx);
            assert!(
                std::iter::from_fn(|| desk.commands.try_recv().ok()).any(|command| matches!(
                    command,
                    Command::Code(CodeCommand::SaveDraft { draft, .. }) if draft == "still here"
                )),
                "{name}: the keyboard stays in the message box"
            );
        }
    }
}

#[gpui_kit::test]
fn a_page_that_was_closed_stays_closed_until_it_is_asked_for(cx: &mut TestAppContext) {
    for at in [AT[1], AT[2]] {
        // Closed with its button, or hidden with the one at the top.
        for hide in ["live-close", "code-live-open"] {
            let name = format!("{at:?} {hide}");
            let desk = desk(cx, at, ThemeMode::Light);
            desk.live(found(1, HERE), cx);
            assert!(open(&desk, cx), "{name}");
            desk.frame(cx, |window, cx| window.click(hide, cx));
            // It goes and comes back, then another one starts.
            let mut gone = found(1, HERE);
            if let Some(run) = &mut gone.run {
                run.phase = LivePhase::Stopped {
                    why: Stopped::NoAnswer,
                };
            }
            for live in [gone, found(1, HERE), found(2, "http://localhost:3000/")] {
                desk.live(live, cx);
                assert!(!open(&desk, cx), "{name}");
            }
            desk.frame(cx, |window, cx| {
                reveal(window, "code-workspace-scroll", "code-live-see", cx);
                window.click("code-live-see", cx);
            });
            assert!(open(&desk, cx), "{name}: it was asked for");
        }
    }
}

/// Nothing the person opened goes away for a page.
#[gpui_kit::test]
fn a_page_does_not_take_the_place_of_what_is_open(cx: &mut TestAppContext) {
    for at in [AT[1], AT[2]] {
        let desk = desk(cx, at, ThemeMode::Light);
        deliver(
            &desk.events,
            CodeEvent::FileOpened {
                session_id: "t".into(),
                path: "index.html".into(),
                text: "<h1>Garden</h1>".into(),
            },
            cx,
        );
        desk.live(found(1, HERE), cx);
        assert!(!open(&desk, cx), "{at:?}: a file is open");

        let desk = self::desk(cx, at, ThemeMode::Light);
        desk.frame(cx, |window, cx| window.click("code-more", cx));
        desk.live(found(1, HERE), cx);
        desk.frame(cx, |window, _| {
            assert!(window.try_find("live-pane").is_none(), "{at:?}: More");
            assert!(window.try_find("code-more-panel").is_some(), "{at:?}");
        });
    }
    // Files has room beside the page only in a wide window.
    let desk = desk(cx, AT[1], ThemeMode::Light);
    desk.frame(cx, |window, cx| {
        if window.try_find("code-files").is_none() {
            window.click("code-toggle-files", cx);
        }
    });
    desk.live(found(1, HERE), cx);
    desk.frame(cx, |window, _| {
        assert!(window.try_find("live-pane").is_none(), "Files");
        assert!(window.try_find("code-files").is_some());
    });
}

/// Opening an address can do something, so one that came from text and is more than a
/// server's first page waits for a press that names it.
#[gpui_kit::test]
fn an_address_with_a_path_never_opens_by_itself(cx: &mut TestAppContext) {
    for (at, address, whole) in [
        (
            AT[1],
            "http://localhost:9000/admin/delete?all=1",
            "localhost:9000/admin/delete?all=1",
        ),
        (
            AT[1],
            "http://localhost:9000/?all=1",
            "localhost:9000/?all=1",
        ),
        (
            AT[2],
            "http://localhost:9000/#/admin",
            "localhost:9000/#/admin",
        ),
        (
            AT[0],
            "http://localhost:9000/admin/delete?all=1",
            "localhost:9000/admin/delete?all=1",
        ),
        (
            AT[3],
            "http://localhost:9000/admin/delete?all=1",
            "localhost:9000/admin/delete?all=1",
        ),
    ] {
        let named = format!("See it running: {whole}");
        let desk = desk(cx, at, ThemeMode::Dark);
        desk.live(found(1, address), cx);
        desk.frame(cx, |window, cx| {
            assert!(window.try_find("live-pane").is_none(), "{at:?} {address}");
            reveal(window, "code-workspace-scroll", "code-live-see", cx);
            for id in ["code-live-see", "code-live-open"] {
                assert_eq!(window.find(id).label(), Some(named.as_str()), "{id}");
            }
            window.click("code-live-see", cx);
        });
        desk.frame(cx, |window, _| {
            assert!(window.try_find("live-page").is_some(), "{at:?} {address}");
        });
        // With the pane open, the next such address is asked about there.
        desk.live(found(2, "http://localhost:9001/other"), cx);
        desk.frame(cx, |window, cx| {
            assert!(window.try_find("live-page").is_none(), "{at:?} {address}");
            assert_eq!(
                window.find("live-heading").label(),
                Some("localhost:9001"),
                "{at:?}"
            );
            assert_eq!(
                window.find("live-named-address").label(),
                Some("localhost:9001/other"),
                "{at:?}"
            );
            reveal(window, "live-message", "live-named-open", cx);
            window.click("live-named-open", cx);
        });
        desk.frame(cx, |window, _| {
            assert!(window.try_find("live-page").is_some(), "{at:?} {address}");
        });
        // One press opens it once: not again when its server comes back.
        let mut gone = found(2, "http://localhost:9001/other");
        if let Some(run) = &mut gone.run {
            run.phase = LivePhase::Stopped {
                why: Stopped::NoAnswer,
            };
        }
        desk.live(gone, cx);
        desk.live(found(2, "http://localhost:9001/other"), cx);
        desk.frame(cx, |window, _| {
            assert!(window.try_find("live-page").is_none(), "{at:?} {address}");
            assert!(window.try_find("live-named-open").is_some(), "{at:?}");
        });
    }
}

/// A page that came up by itself does not cover the conversation when the window gets
/// smaller; one the person asked for stays in front.
#[gpui_kit::test]
fn a_smaller_window_puts_the_conversation_first(cx: &mut TestAppContext) {
    for asked in [false, true] {
        let desk = desk(cx, AT[1], ThemeMode::Light);
        desk.live(found(1, HERE), cx);
        assert!(open(&desk, cx));
        if asked {
            desk.frame(cx, |window, cx| window.click("live-close", cx));
            desk.frame(cx, |window, cx| window.click("code-live-open", cx));
        }
        cx.simulate_window_resize(desk.window.into(), size(px(640.), px(420.)));
        assert_eq!(open(&desk, cx), asked);
        desk.frame(cx, |window, _| {
            assert_eq!(window.try_find("code-live-note").is_none(), asked);
        });
    }
}

/// Without a command of its own, Run asks the helper as before.
#[gpui_kit::test]
fn other_projects_still_ask_the_helper(cx: &mut TestAppContext) {
    let desk = desk(cx, AT[1], ThemeMode::Light);
    desk.frame(cx, |window, cx| {
        assert_eq!(window.find("code-run").label(), Some("Run this project"));
        window.click("code-run", cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::Run {
            session_id: "t".into()
        }
    );
    desk.frame(cx, |window, _| {
        assert!(window.try_find("live-pane").is_none());
    });
}

/// `/see-it-running` opens the pane, which says what Start would run; it starts nothing.
#[gpui_kit::test]
fn the_shortcut_opens_the_pane_and_starts_nothing(cx: &mut TestAppContext) {
    let desk = desk(cx, AT[1], ThemeMode::Light);
    desk.live(
        LiveOutput {
            plan: Some(plan()),
            run: None,
        },
        cx,
    );
    desk.frame(cx, |window, cx| {
        desk.shell.update(cx, |shell, cx| {
            shell.select_tab(NavTab::Chat, cx);
            shell.fill_composer_draft("/see-it-running", window, cx);
            // A bare slash command opens its card in Chat first.
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
        window.click("help-open-action", cx);
    });
    desk.frame(cx, |window, _| {
        assert_eq!(
            window.find("live-idle").label(),
            Some("See your project here while it runs.")
        );
        assert_eq!(window.find("live-command").label(), Some("npm run dev"));
    });
    assert!(
        !std::iter::from_fn(|| desk.commands.try_recv().ok())
            .any(|command| matches!(command, Command::Code(CodeCommand::Live(_))))
    );
}
