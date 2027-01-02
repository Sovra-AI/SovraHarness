//! A session that is a coding program's own screen: its page says where the
//! program stands above the screen, a pane on the Sessions page shows the same
//! screen, and New session offers the screen for the helpers that have one. Each
//! at the smallest window, a wide one and at 200% text, in both themes.

use super::*;
use sovra_core::code::{
    Surface,
    console::AGENT,
    engine::{engine_name, tui_takes_model},
    terminal_state::TerminalState,
};

const WORKING_ON: &str = "Reading the login form";

/// A session whose helper runs in its own screen.
fn program(number: u32, id: &str, title: &str, engine: &str) -> CodeSessionSummary {
    CodeSessionSummary {
        surface: Surface::Terminal,
        ..numbered(number, id, title, Some(engine))
    }
}

/// The program's screen arrives, as it does once the program has drawn.
fn draws(desk: &Desk, id: &str, cx: &mut TestAppContext) {
    desk.deliver(
        CodeEvent::Console {
            session_id: id.into(),
            console: AGENT,
            screen: Some(shell_screen()),
        },
        cx,
    );
}

fn tells(desk: &Desk, id: &str, state: TerminalState, cx: &mut TestAppContext) {
    desk.deliver(
        CodeEvent::TerminalAgent {
            session_id: id.into(),
            state,
            working_on: WORKING_ON.into(),
        },
        cx,
    );
}

fn label(window: &gpui_kit::Window, id: &'static str) -> String {
    window.find(id).label().unwrap_or_default().to_string()
}

/// The whole of `id` is inside the window.
fn in_window(
    window: &gpui_kit::Window,
    id: impl Into<gpui_kit::ElementId>,
    at: &str,
) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    let id: gpui_kit::ElementId = id.into();
    let bounds = window.find(id.clone()).bounds();
    let view = window.viewport_size();
    assert!(
        bounds.left() >= px(-1.)
            && bounds.top() >= px(-1.)
            && bounds.right() <= view.width + px(1.)
            && bounds.bottom() <= view.height + px(1.),
        "{at}: {id:?} is inside the window: {bounds:?} in {view:?}"
    );
    bounds
}

/// The same, and it takes some room there.
fn seen(
    window: &gpui_kit::Window,
    id: impl Into<gpui_kit::ElementId>,
    at: &str,
) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    let id: gpui_kit::ElementId = id.into();
    let bounds = in_window(window, id.clone(), at);
    assert!(
        bounds.size.width > px(0.) && bounds.size.height > px(0.),
        "{at}: {id:?} takes room: {bounds:?}"
    );
    bounds
}

/// The smallest window at 200% text. The page's one line wraps to several there
/// and leaves its screen no height; the tests that say so are at the end.
fn cramped(size: (f32, f32, u16)) -> bool {
    size == SIZES[3]
}

/// `inner` lies within `outer`.
fn within(
    inner: gpui_kit::Bounds<gpui_kit::Pixels>,
    outer: gpui_kit::Bounds<gpui_kit::Pixels>,
    what: &str,
) {
    assert!(
        inner.left() >= outer.left() - px(1.)
            && inner.top() >= outer.top() - px(1.)
            && inner.right() <= outer.right() + px(1.)
            && inner.bottom() <= outer.bottom() + px(1.),
        "{what}: {inner:?} in {outer:?}"
    );
}

/// The next size starts with this window gone: an open terminal keeps telling its
/// shell how wide it is.
fn close(desk: &Desk, cx: &mut TestAppContext) {
    cx.update_window(desk.window, |_, window, _| window.remove_window())
        .expect("the window is open");
    settle(cx);
}

/// Opens an agent's pane where the page folds the others to a line each.
fn unfold(window: &mut gpui_kit::Window, row: &'static str, cx: &mut gpui_kit::App) {
    if window.try_find(row).is_some() {
        reveal(window, "code-agents", row, cx);
        window.click(row, cx);
        window.render_frame(cx);
    }
}

fn open_new_agent(desk: &Desk, cx: &mut TestAppContext) {
    desk.draw(cx, |window, cx| {
        show_all(window, cx);
        reveal(window, "code-agents", "code-agents-new", cx);
        window.click("code-agents-new", cx);
        window.render_frame(cx);
    });
}

/// Brings a control of New session into view and checks it is inside the window.
fn shown(window: &mut gpui_kit::Window, id: &'static str, at: &str, cx: &mut gpui_kit::App) {
    reveal(window, "code-new-agent", id, cx);
    seen(window, id, at);
}

#[gpui_kit::test]
fn a_running_program_fills_its_page_under_one_line_at_every_size(cx: &mut TestAppContext) {
    for size in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let at = format!("{mode:?} {size:?}");
            let desk = desk_with(
                cx,
                size,
                &[program(1, "one", "Fix the login page", "claude")],
            );
            cx.update(|cx| Theme::change(mode, None, cx));
            tells(&desk, "one", TerminalState::Waiting { rang: false }, cx);
            draws(&desk, "one", cx);
            desk.draw(cx, |window, cx| {
                for _ in 0..4 {
                    window.render_frame(cx);
                }
                let page = seen(window, "code-program-page", &at);
                let status = seen(window, "code-program-status", &at);
                let panel = in_window(window, "code-console-panel", &at);
                within(status, page, &format!("{at}: the line is on the page"));
                within(panel, page, &format!("{at}: the screen is on the page"));
                assert!(window.try_find("code-console").is_some(), "{at}: a screen");
                if !cramped(size) {
                    seen(window, "code-console-panel", &at);
                    let terminal = seen(window, "code-console", &at);
                    within(terminal, panel, &format!("{at}: the screen is in its box"));
                }
                assert!(
                    status.bottom() <= panel.top() + px(1.),
                    "{at}: the line stands above the screen: {status:?} over {panel:?}"
                );
                let name = engine_name(Some("claude"));
                let words = TerminalState::Waiting { rang: false }.words();
                assert_eq!(
                    label(window, "code-program-status"),
                    format!("{name}: {words}. {WORKING_ON}"),
                    "{at}"
                );
                let end = seen(window, "code-program-end", &at);
                within(end, status, &format!("{at}: End is on the line"));
                assert!(
                    window.try_find("code-program-resume").is_none(),
                    "{at}: nothing to resume while it runs"
                );
                assert!(
                    window.try_find("code-program-idle").is_none(),
                    "{at}: the screen takes the place of the note"
                );
            });
            desk.drain();
            desk.draw(cx, |window, cx| window.click("code-program-end", cx));
            assert!(
                desk.drain()
                    .contains(&Command::Code(CodeCommand::ConsoleClose {
                        session_id: "one".into(),
                        console: AGENT,
                    })),
                "{at}: End closes the program"
            );
            close(&desk, cx);
        }
    }
}

#[gpui_kit::test]
fn a_program_that_is_not_running_says_so_and_offers_resume_at_every_size(cx: &mut TestAppContext) {
    for size in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let at = format!("{mode:?} {size:?}");
            let desk = desk_with(
                cx,
                size,
                &[program(1, "one", "Fix the login page", "claude")],
            );
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.draw(cx, |window, cx| {
                for _ in 0..4 {
                    window.render_frame(cx);
                }
                let page = seen(window, "code-program-page", &at);
                let status = seen(window, "code-program-status", &at);
                let idle = seen(window, "code-program-idle", &at);
                let panel = seen(window, "code-console-panel", &at);
                let resume = seen(window, "code-program-resume", &at);
                within(status, page, &format!("{at}: the line is on the page"));
                within(panel, page, &format!("{at}: the note's box is on the page"));
                if !cramped(size) {
                    within(idle, panel, &format!("{at}: the note is in its box"));
                }
                within(resume, status, &format!("{at}: Resume is on the line"));
                assert!(
                    status.bottom() <= idle.top() + px(1.),
                    "{at}: the line stands above the note: {status:?} over {idle:?}"
                );
                let name = engine_name(Some("claude"));
                assert_eq!(
                    label(window, "code-program-status"),
                    format!("{name}: Not running"),
                    "{at}"
                );
                assert!(
                    window.try_find("code-console").is_none(),
                    "{at}: there is no screen to show"
                );
                assert!(
                    window.try_find("code-program-end").is_none(),
                    "{at}: nothing to end"
                );
            });
            // A program that ended says how, and can still be carried on.
            tells(&desk, "one", TerminalState::Ended { ok: true }, cx);
            desk.drain();
            desk.draw(cx, |window, cx| {
                window.render_frame(cx);
                let name = engine_name(Some("claude"));
                let words = TerminalState::Ended { ok: true }.words();
                assert_eq!(
                    label(window, "code-program-status"),
                    format!("{name}: {words}"),
                    "{at}"
                );
                seen(window, "code-program-resume", &at);
                window.click("code-program-resume", cx);
            });
            assert!(
                desk.drain().iter().any(|command| matches!(
                    command,
                    Command::Code(CodeCommand::ConsoleOpen { session_id, console, .. })
                        if session_id == "one" && *console == AGENT
                )),
                "{at}: Resume starts the program again"
            );
            close(&desk, cx);
        }
    }
}

#[gpui_kit::test]
fn a_pane_shows_its_programs_screen_or_says_it_is_not_running_at_every_size(
    cx: &mut TestAppContext,
) {
    // Agent number, then the program's own console number.
    let running = ("code-program-pane", 10_usize);
    let idle = ("code-program-pane-idle", 20_usize);
    for size in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let at = format!("{mode:?} {size:?}");
            let desk = desk_with(
                cx,
                size,
                &[
                    program(1, "one", "Fix the login page", "claude"),
                    program(2, "two", "Write the tests", "codex"),
                ],
            );
            cx.update(|cx| Theme::change(mode, None, cx));
            tells(&desk, "one", TerminalState::Working, cx);
            draws(&desk, "one", cx);
            desk.draw(cx, |window, cx| {
                show_all(window, cx);
                for _ in 0..4 {
                    window.render_frame(cx);
                }
                let view = window.viewport_size();
                unfold(window, "code-agent-row-one", cx);
                reveal(window, "code-agents", running, cx);
                let pane = window.find(running).bounds();
                let card = window.find("code-agent-card-one").bounds();
                within(pane, card, &format!("{at}: the screen is in its pane"));
                assert!(
                    pane.left() >= px(-1.) && pane.right() <= view.width + px(1.),
                    "{at}: the screen is inside the window: {pane:?}"
                );
                assert!(
                    pane.size.width > px(0.) && pane.size.height > px(0.),
                    "{at}: the screen takes room: {pane:?}"
                );
                let terminal = window.find(("pane-console", running.1)).bounds();
                within(terminal, pane, &format!("{at}: the terminal is in its box"));
                assert!(
                    window
                        .try_find(("code-program-pane-idle", running.1))
                        .is_none(),
                    "{at}: a running program has no note"
                );

                unfold(window, "code-agent-row-two", cx);
                reveal(window, "code-agents", idle, cx);
                let note = window.find(idle).bounds();
                let card = window.find("code-agent-card-two").bounds();
                within(note, card, &format!("{at}: the note is in its pane"));
                assert!(
                    note.left() >= px(-1.) && note.right() <= view.width + px(1.),
                    "{at}: the note is inside the window: {note:?}"
                );
                assert!(
                    note.size.width > px(0.) && note.size.height > px(0.),
                    "{at}: the note takes room: {note:?}"
                );
                assert!(
                    window.try_find(("code-program-pane", idle.1)).is_none(),
                    "{at}: no screen for a program that is not running"
                );
            });
            close(&desk, cx);
        }
    }
}

#[gpui_kit::test]
fn new_session_offers_its_own_screen_to_the_helpers_that_have_one_at_every_size(
    cx: &mut TestAppContext,
) {
    assert!(tui_takes_model("claude") && !tui_takes_model("opencode"));
    for size in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let at = format!("{mode:?} {size:?}");
            let desk = desk(cx, size);
            cx.update(|cx| Theme::change(mode, None, cx));
            open_new_agent(&desk, cx);
            desk.draw(cx, |window, cx| {
                window.input("Add a photo page", cx);
                // Sovra's own helper has no screen of its own to offer.
                shown(window, "code-new-agent-who-sovra", &at, cx);
                window.click("code-new-agent-who-sovra", cx);
                window.render_frame(cx);
                for id in [
                    "code-new-agent-screen",
                    "code-new-agent-screen-hint",
                    "code-new-agent-engine-model-field",
                ] {
                    assert!(window.try_find(id).is_none(), "{at}: no {id} for Sovra");
                }

                // A program with its own screen: the switch is on, with its model.
                shown(window, "code-new-agent-who-claude", &at, cx);
                window.click("code-new-agent-who-claude", cx);
                window.render_frame(cx);
                shown(window, "code-new-agent-screen", &at, cx);
                shown(window, "code-new-agent-screen-hint", &at, cx);
                assert!(
                    label(window, "code-new-agent-screen-hint").contains("as it does in your own"),
                    "{at}: {}",
                    label(window, "code-new-agent-screen-hint")
                );
                assert!(window.try_find("code-new-agent-mode").is_none(), "{at}");
                assert!(label(window, "code-new-agent-screen-hint").contains("own permissions"));
                shown(window, "code-new-agent-engine-model", &at, cx);
                let field = window.find("code-new-agent-engine-model-field").bounds();
                let input = window.find("code-new-agent-engine-model").bounds();
                within(
                    input,
                    field,
                    &format!("{at}: the model's box is in its field"),
                );

                // Off: it answers in the conversation, and there is no model to name.
                shown(window, "code-new-agent-screen", &at, cx);
                window.click("code-new-agent-screen", cx);
                window.render_frame(cx);
                assert!(window.try_find("code-new-agent-mode").is_some(), "{at}");
                assert!(
                    window
                        .try_find("code-new-agent-engine-model-field")
                        .is_none(),
                    "{at}: no model for a helper that answers in the conversation"
                );
                shown(window, "code-new-agent-screen-hint", &at, cx);
                assert!(
                    label(window, "code-new-agent-screen-hint").contains("Sovra's conversation"),
                    "{at}: {}",
                    label(window, "code-new-agent-screen-hint")
                );
                // On again: the model comes back.
                shown(window, "code-new-agent-screen", &at, cx);
                window.click("code-new-agent-screen", cx);
                window.render_frame(cx);
                shown(window, "code-new-agent-engine-model", &at, cx);

                // A program that chooses its model inside itself.
                shown(window, "code-new-agent-who-opencode", &at, cx);
                window.click("code-new-agent-who-opencode", cx);
                window.render_frame(cx);
                shown(window, "code-new-agent-screen", &at, cx);
                shown(window, "code-new-agent-screen-hint", &at, cx);
                assert!(
                    label(window, "code-new-agent-screen-hint").contains("Choose its model inside"),
                    "{at}: {}",
                    label(window, "code-new-agent-screen-hint")
                );
                assert!(
                    window
                        .try_find("code-new-agent-engine-model-field")
                        .is_none(),
                    "{at}: OpenCode is not given a model here"
                );

                // The model typed for Claude goes with the start, in its own screen.
                shown(window, "code-new-agent-who-claude", &at, cx);
                window.click("code-new-agent-who-claude", cx);
                window.render_frame(cx);
                shown(window, "code-new-agent-engine-model", &at, cx);
                window.click("code-new-agent-engine-model", cx);
                window.input("opus", cx);
                shown(window, "code-new-agent-start", &at, cx);
            });
            desk.drain();
            desk.draw(cx, |window, cx| window.click("code-new-agent-start", cx));
            let sent = desk.drain();
            let start = sent
                .iter()
                .find_map(|command| match command {
                    Command::Code(CodeCommand::StartAgent(start)) => Some(start.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{at}: nothing was started among {sent:?}"));
            assert_eq!(start.prompt, "Add a photo page", "{at}");
            assert_eq!(start.engine.as_deref(), Some("claude"), "{at}");
            assert_eq!(start.surface, Surface::Terminal, "{at}");
            assert_eq!(start.engine_model.as_deref(), Some("opus"), "{at}");
        }
    }
}

/// `/tidy` is a command file of the project, which Sovra runs for its own helper. The
/// program has commands of its own: what is written to it goes in as it stands.
#[gpui_kit::test]
fn a_slash_in_a_pane_is_the_programs_own_when_it_has_its_own_screen(cx: &mut TestAppContext) {
    let desk = desk_with(
        cx,
        SIZES[2],
        &[
            program(1, "one", "Fix the login page", "claude"),
            numbered(2, "two", "Write the tests", None),
        ],
    );
    for id in ["one", "two"] {
        desk.deliver(
            CodeEvent::SlashCommandsLoaded {
                session_id: id.into(),
                commands: vec![sovra_core::code::SlashCommand {
                    name: "tidy".into(),
                    description: "Tidies up".into(),
                    agent: None,
                    model: None,
                    subagent: false,
                    template: "Tidy $ARGUMENTS".into(),
                    source: sovra_core::code::SlashCommandSource::Project,
                }],
            },
            cx,
        );
    }
    tells(&desk, "one", TerminalState::Working, cx);
    draws(&desk, "one", cx);
    desk.draw(cx, show_all);
    desk.drain();
    desk.draw(cx, |window, cx| {
        for id in ["one", "two"] {
            let [draft, send] = ["draft", "send"]
                .map(|part| gpui_kit::SharedString::from(format!("code-agent-{part}-{id}")));
            reveal(window, "code-agents", draft.clone(), cx);
            window.click(draft, cx);
            window.input("/tidy the forms", cx);
            reveal(window, "code-agents", send.clone(), cx);
            window.click(send, cx);
            window.render_frame(cx);
        }
    });
    let sent = desk.drain();
    assert!(
        sent.contains(&Command::Code(CodeCommand::Send {
            session_id: "one".into(),
            prompt: "/tidy the forms".into(),
        })),
        "{sent:?}"
    );
    assert!(
        sent.contains(&Command::Code(CodeCommand::RunSlash {
            session_id: "two".into(),
            name: "tidy".into(),
            arguments: "the forms".into(),
        })),
        "Sovra's own helper runs the command file: {sent:?}"
    );
}

/// Enter could take the answer that the program has highlighted, such as "Yes".
#[gpui_kit::test]
fn a_message_stays_in_its_box_while_the_program_asked_for_the_person(cx: &mut TestAppContext) {
    let desk = desk_with(
        cx,
        SIZES[2],
        &[
            program(1, "one", "Fix the login page", "claude"),
            numbered(2, "two", "Write the tests", None),
        ],
    );
    let sends = |desk: &Desk| {
        let sent = desk.drain();
        let told = |command: &&Command| {
            matches!(command, Command::Code(CodeCommand::Send { prompt, .. })
                if prompt == "Use the other file")
        };
        sent.iter().filter(told).count()
    };
    let send = |desk: &Desk, cx: &mut TestAppContext| {
        desk.draw(cx, |window, cx| {
            reveal(window, "code-agents", "code-agent-send-one", cx);
            window.click("code-agent-send-one", cx);
            window.render_frame(cx);
        });
    };
    let written = |desk: &Desk, cx: &mut TestAppContext| {
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            (window.find_by_label("Message for Fix the login page"))
                .value()
                .unwrap_or_default()
                .to_owned()
        })
    };
    tells(&desk, "one", TerminalState::Waiting { rang: true }, cx);
    draws(&desk, "one", cx);
    desk.draw(cx, show_all);
    desk.draw(cx, |window, cx| {
        reveal(window, "code-agents", "code-agent-draft-one", cx);
        window.click("code-agent-draft-one", cx);
        window.input("Use the other file", cx);
    });
    send(&desk, cx);
    assert_eq!(sends(&desk), 0, "typed on a question");
    assert_eq!(written(&desk, cx), "Use the other file", "nothing is lost");
    desk.draw(cx, |window, _| {
        let why = label(window, "code-error");
        assert!(why.contains("waiting for your answer"), "{why}");
    });

    tells(&desk, "one", TerminalState::Waiting { rang: false }, cx);
    send(&desk, cx);
    assert_eq!(sends(&desk), 1);
    assert_eq!(written(&desk, cx), "");
}

/// The saved settings arrive, with the Web search switch on or off.
fn web_search(desk: &Desk, on: bool, cx: &mut TestAppContext) {
    let mut preferences = sovra_core::models::ModelPreferences::default();
    preferences.agent_settings.web_search_enabled = on;
    desk.events
        .send_blocking(Event::Models(sovra_core::models::ModelEvent::Loaded {
            connections: Vec::new(),
            preferences,
        }))
        .expect("the window listens");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn new_session_says_what_web_search_off_does_to_the_chosen_program(cx: &mut TestAppContext) {
    const HINT: &str = "code-new-agent-web-hint";
    for size in SIZES {
        let at = format!("{size:?}");
        let desk = desk(cx, size);
        web_search(&desk, true, cx);
        open_new_agent(&desk, cx);
        desk.draw(cx, |window, cx| {
            shown(window, "code-new-agent-who-claude", &at, cx);
            window.click("code-new-agent-who-claude", cx);
            window.render_frame(cx);
            assert!(window.try_find(HINT).is_none(), "{at}: nothing to say");
        });
        web_search(&desk, false, cx);
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            shown(window, HINT, &at, cx);
            let words = label(window, HINT);
            assert!(
                words.contains("starts without its own web search"),
                "{words}"
            );
            // In Sovra's conversation it is not told, and the page says so.
            shown(window, "code-new-agent-screen", &at, cx);
            window.click("code-new-agent-screen", cx);
            window.render_frame(cx);
            shown(window, HINT, &at, cx);
            let words = label(window, HINT);
            assert!(words.contains("Claude can still look things up"), "{words}");
            // Nor is a program that cannot be told.
            shown(window, "code-new-agent-who-opencode", &at, cx);
            window.click("code-new-agent-who-opencode", cx);
            window.render_frame(cx);
            shown(window, HINT, &at, cx);
            let words = label(window, HINT);
            assert!(
                words.contains("OpenCode can still look things up"),
                "{words}"
            );
            // Sovra's own helper follows the switch: there is nothing to warn about.
            shown(window, "code-new-agent-who-sovra", &at, cx);
            window.click("code-new-agent-who-sovra", cx);
            window.render_frame(cx);
            assert!(window.try_find(HINT).is_none(), "{at}");
        });
        close(&desk, cx);
    }
}

// The smallest window at the largest text, and the model's field.

#[gpui_kit::test]
fn the_programs_screen_keeps_some_height_in_the_smallest_window_at_200_percent(
    cx: &mut TestAppContext,
) {
    let size = SIZES[3];
    let at = format!("{size:?}");
    let desk = desk_with(
        cx,
        size,
        &[program(1, "one", "Fix the login page", "claude")],
    );
    tells(&desk, "one", TerminalState::Waiting { rang: false }, cx);
    draws(&desk, "one", cx);
    desk.draw(cx, |window, cx| {
        for _ in 0..4 {
            window.render_frame(cx);
        }
        // The rows scripted here are not resized to the box as a real program's
        // are, so it is the box that is measured: in the window, and at least as tall as
        // the line above it, which is three rows of the program's text.
        let panel = seen(window, "code-console-panel", &at);
        let status = seen(window, "code-program-status", &at);
        assert!(
            panel.size.height >= status.size.height,
            "{at}: the screen keeps room: {panel:?} under {status:?}"
        );
    });
    close(&desk, cx);
}

#[gpui_kit::test]
fn the_not_running_note_fits_its_box_in_the_smallest_window_at_200_percent(
    cx: &mut TestAppContext,
) {
    let size = SIZES[3];
    let at = format!("{size:?}");
    let desk = desk_with(
        cx,
        size,
        &[program(1, "one", "Fix the login page", "claude")],
    );
    desk.draw(cx, |window, cx| {
        for _ in 0..4 {
            window.render_frame(cx);
        }
        let idle = seen(window, "code-program-idle", &at);
        let panel = seen(window, "code-console-panel", &at);
        within(idle, panel, &format!("{at}: the note is in its box"));
    });
    close(&desk, cx);
}

#[gpui_kit::test]
fn the_models_field_is_as_tall_as_its_label_and_box(cx: &mut TestAppContext) {
    for size in SIZES {
        let at = format!("{size:?}");
        let desk = desk(cx, size);
        open_new_agent(&desk, cx);
        desk.draw(cx, |window, cx| {
            reveal(window, "code-new-agent", "code-new-agent-who-claude", cx);
            window.click("code-new-agent-who-claude", cx);
            window.render_frame(cx);
            reveal(window, "code-new-agent", "code-new-agent-engine-model", cx);
            let field = window.find("code-new-agent-engine-model-field").bounds();
            let input = window.find("code-new-agent-engine-model").bounds();
            assert!(
                field.size.height <= input.size.height * 3.,
                "{at}: no empty room under the model's box: {field:?} around {input:?}"
            );
        });
    }
}
