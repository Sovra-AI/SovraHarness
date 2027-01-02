//! New agent: every helper is listed with how it stands and its one button, Start
//! says why it is not available, and Sovra asks before it saves a starting point or
//! puts a second agent in a busy folder. Each is done at the smallest window, a
//! wide one and at 200% text, and the questions with the keyboard alone.

use super::*;
use sovra_core::code::{
    console::{ConsoleScreen, FIRST},
    engine::{ENGINES, EngineSignIn, SIGN_IN_ENDED_EARLY, sign_in_terminal},
    secret_files,
    starting_point::{Agreed, BUSY_QUESTION, StartingPoint, question},
};

/// New agent, with the keyboard in its box.
fn open_new_agent(desk: &Desk, cx: &mut TestAppContext) {
    desk.draw(cx, |window, cx| {
        show_all(window, cx);
        reveal(window, "code-agents", "code-agents-new", cx);
        window.click("code-agents-new", cx);
        window.render_frame(cx);
    });
}

fn label(window: &gpui_kit::Window, id: &str) -> String {
    window
        .find(gpui_kit::SharedString::from(id.to_owned()))
        .label()
        .unwrap_or_default()
        .to_string()
}

fn shown(window: &mut gpui_kit::Window, id: &str, cx: &mut gpui_kit::App) {
    reveal(
        window,
        "code-new-agent",
        gpui_kit::SharedString::from(id.to_owned()),
        cx,
    );
}

fn start(own_copy: bool, starting_point: StartingPoint) -> AgentStart {
    AgentStart {
        name: None,
        create_folder: false,
        feature: None,
        folder: PROJECT.into(),
        prompt: "Add a photo page".into(),
        engine: None,
        mode: PermissionMode::Manual,
        own_copy,
        starting_point,
        surface: sovra_core::code::Surface::Transcript,
        engine_model: None,
    }
}

/// Types the request and presses Start while agent one works in the project.
fn start_beside_a_working_agent(desk: &Desk, cx: &mut TestAppContext) {
    desk.starts("one", cx);
    open_new_agent(desk, cx);
    desk.drain();
    desk.draw(cx, |window, cx| {
        window.input("Add a photo page", cx);
        shown(window, "code-new-agent-who-sovra", cx);
        window.click("code-new-agent-who-sovra", cx);
        shown(window, "code-new-agent-start", cx);
        window.click("code-new-agent-start", cx);
    });
}

#[gpui_kit::test]
fn every_helper_is_listed_with_how_it_stands_and_its_one_button(cx: &mut TestAppContext) {
    for (at, mode) in SIZES.into_iter().zip([
        ThemeMode::Light,
        ThemeMode::Dark,
        ThemeMode::Light,
        ThemeMode::Dark,
    ]) {
        let desk = desk(cx, at);
        cx.update(|cx| Theme::change(mode, None, cx));
        desk.deliver(
            CodeEvent::EngineSignIn {
                engine: "codex".into(),
                sign_in: Some(EngineSignIn::Needed),
            },
            cx,
        );
        desk.drain();
        open_new_agent(&desk, cx);
        assert!(
            desk.drain()
                .contains(&Command::Code(CodeCommand::CheckEngines)),
            "Sovra looks at the helpers when the list opens at {at:?}"
        );
        desk.draw(cx, |window, cx| {
            for (id, stands) in [
                ("sovra", "Sovra: Ready"),
                ("claude", "Claude: Ready"),
                ("codex", "Codex: Needs sign-in"),
                ("grok", "Grok: Not on this computer"),
                ("opencode", "OpenCode: Not on this computer"),
                ("antigravity", "Antigravity: Not on this computer"),
            ] {
                shown(window, &format!("code-new-agent-who-{id}"), cx);
                assert_eq!(
                    label(window, &format!("code-new-agent-helper-{id}")),
                    stands,
                    "at {at:?}"
                );
            }
            assert_eq!(ENGINES.len(), 5, "a new helper needs its row checked here");
            for ready in ["sovra", "claude"] {
                assert!(
                    window
                        .try_find(gpui_kit::SharedString::from(format!(
                            "code-new-agent-helper-action-{ready}"
                        )))
                        .is_none(),
                    "a ready helper needs no button at {at:?}"
                );
            }
            shown(window, "code-new-agent-helper-action-antigravity", cx);
            assert_eq!(
                label(window, "code-new-agent-helper-action-antigravity"),
                "Set up Antigravity"
            );
            shown(window, "code-new-agent-helper-action-opencode", cx);
            assert_eq!(
                label(window, "code-new-agent-helper-action-opencode"),
                "Install OpenCode"
            );
            window.click("code-new-agent-helper-action-opencode", cx);
        });
        assert_eq!(
            take(&desk.commands),
            CodeCommand::InstallEngine {
                engine: "opencode".into()
            },
            "Install needs no open session at {at:?}"
        );
        desk.draw(cx, |window, cx| {
            shown(window, "code-new-agent-helper-action-codex", cx);
            assert_eq!(
                label(window, "code-new-agent-helper-action-codex"),
                "Sign in to Codex"
            );
            window.click("code-new-agent-helper-action-codex", cx);
        });
        assert!(
            matches!(
                take(&desk.commands),
                CodeCommand::SignInEngine { engine, cols, rows } if engine == "codex" && cols > 0 && rows > 0
            ),
            "at {at:?}"
        );
        // Codex signs in with its own steps, shown in a terminal on the same page.
        let terminal = sign_in_terminal("codex");
        desk.deliver(
            CodeEvent::EngineSignIn {
                engine: "codex".into(),
                sign_in: Some(EngineSignIn::Terminal {
                    command: "codex login".into(),
                }),
            },
            cx,
        );
        desk.deliver(
            CodeEvent::Console {
                session_id: terminal.clone(),
                console: FIRST,
                screen: Some(ConsoleScreen {
                    rows: vec!["Open this page to sign in:".into()],
                    cols: 80,
                    ..ConsoleScreen::default()
                }),
            },
            cx,
        );
        desk.drain();
        desk.draw(cx, |window, cx| {
            shown(window, "code-sign-in-words-codex", cx);
            assert!(
                label(window, "code-sign-in-words-codex").contains("never with Sovra"),
                "at {at:?}"
            );
            // Its terminal has the keyboard: what is typed goes to Codex's sign-in.
            window.render_frame(cx);
            window.press("y", cx);
        });
        let typed = desk.drain();
        assert!(
            typed.iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::ConsoleInput { session_id, console, data })
                    if *session_id == terminal && *console == FIRST && data == "y"
            )),
            "keys go to the sign-in at {at:?}: {typed:?}"
        );
        desk.draw(cx, |window, cx| {
            shown(window, "code-sign-in-close-codex", cx);
            window.click("code-sign-in-close-codex", cx);
        });
        assert_eq!(
            take(&desk.commands),
            CodeCommand::ConsoleClose {
                session_id: terminal.clone(),
                console: FIRST
            }
        );
        // Signed in: the row is ready and its terminal is put away.
        desk.deliver(
            CodeEvent::EngineSignIn {
                engine: "codex".into(),
                sign_in: None,
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            shown(window, "code-new-agent-who-codex", cx);
            assert_eq!(label(window, "code-new-agent-helper-codex"), "Codex: Ready");
            assert!(
                window.try_find("code-sign-in-words-codex").is_none()
                    && window
                        .try_find("code-new-agent-helper-action-codex")
                        .is_none(),
                "at {at:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn start_says_why_it_is_not_available_and_enter_says_the_same(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        desk.deliver(
            CodeEvent::EngineSignIn {
                engine: "codex".into(),
                sign_in: Some(EngineSignIn::Needed),
            },
            cx,
        );
        open_new_agent(&desk, cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            assert!(
                window.try_find("code-new-agent-reason").is_none(),
                "nothing is said before the person has done anything at {at:?}"
            );
            shown(window, "code-new-agent-prompt", cx);
            window.click("code-new-agent-prompt", cx);
            window.press("enter", cx);
        });
        desk.draw(cx, |window, cx| {
            shown(window, "code-new-agent-reason", cx);
            assert_eq!(
                label(window, "code-new-agent-reason"),
                "Say what the session should do in the box above."
            );
            shown(window, "code-new-agent-prompt", cx);
            window.click("code-new-agent-prompt", cx);
            window.input("Add a photo page", cx);
            window.render_frame(cx);
            assert!(
                window.try_find("code-new-agent-reason").is_none(),
                "nothing is missing now at {at:?}"
            );
            shown(window, "code-new-agent-who-codex", cx);
            window.click("code-new-agent-who-codex", cx);
            shown(window, "code-new-agent-reason", cx);
            assert_eq!(
                label(window, "code-new-agent-reason"),
                "Codex needs sign-in first. Press Sign in to Codex, or choose another helper."
            );
            // Enter says the same and starts nothing.
            shown(window, "code-new-agent-prompt", cx);
            window.click("code-new-agent-prompt", cx);
            window.press("enter", cx);
            window.render_frame(cx);
        });
        assert!(
            !desk
                .drain()
                .iter()
                .any(|command| matches!(command, Command::Code(CodeCommand::StartAgent(_)))),
            "nothing starts with a helper that is signed out at {at:?}"
        );
        desk.draw(cx, |window, cx| {
            shown(window, "code-new-agent-reason", cx);
            shown(window, "code-new-agent-who-claude", cx);
            window.click("code-new-agent-who-claude", cx);
            window.render_frame(cx);
            assert!(window.try_find("code-new-agent-reason").is_none());
            shown(window, "code-new-agent-prompt", cx);
            window.click("code-new-agent-prompt", cx);
            window.press("enter", cx);
        });
        assert!(matches!(
            take(&desk.commands),
            CodeCommand::StartAgent(start)
                if start.prompt == "Add a photo page" && start.engine.as_deref() == Some("claude")
        ));
    }
}

#[gpui_kit::test]
fn a_starting_point_is_asked_for_once_and_answered_with_the_keyboard(cx: &mut TestAppContext) {
    for (at, mode) in SIZES.into_iter().zip([
        ThemeMode::Light,
        ThemeMode::Dark,
        ThemeMode::Light,
        ThemeMode::Dark,
    ]) {
        let desk = desk(cx, at);
        cx.update(|cx| Theme::change(mode, None, cx));
        start_beside_a_working_agent(&desk, cx);
        // Another agent is at work there, so this one is given its own copy.
        assert_eq!(
            take(&desk.commands),
            CodeCommand::StartAgent(start(true, StartingPoint::Ask))
        );
        desk.deliver(
            CodeEvent::StartingPointNeeded {
                start: start(true, StartingPoint::Ask),
                files: 12,
                private: 2,
                secret: Vec::new(),
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            shown(window, "code-new-agent-question-words", cx);
            assert_eq!(label(window, "code-new-agent-question-words"), question(12));
            shown(window, "code-new-agent-question-left-out", cx);
            assert!(
                label(window, "code-new-agent-question-left-out")
                    .starts_with("2 files that look private"),
                "what is left out is said before the yes at {at:?}"
            );
            assert_eq!(
                window.find("code-new-agent-question").focused(),
                Some(true),
                "the question has the keyboard at {at:?}"
            );
            for answer in ["save", "without-copy", "wait"] {
                shown(window, &format!("code-new-agent-answer-{answer}"), cx);
            }
            assert!(
                window.try_find("code-new-agent-status").is_none(),
                "nothing is starting while Sovra asks at {at:?}"
            );
            // Enter on the question itself answers nothing: saving needs a choice.
            window.press("enter", cx);
        });
        assert!(
            !desk
                .drain()
                .iter()
                .any(|command| matches!(command, Command::Code(CodeCommand::StartAgent(_)))),
            "nothing is saved without an answer at {at:?}"
        );
        desk.draw(cx, |window, cx| {
            window.press("tab", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("code-new-agent-answer-save").focused(),
                Some(true),
                "Tab reaches the first answer at {at:?}"
            );
            window.press("enter", cx);
        });
        assert_eq!(
            take(&desk.commands),
            CodeCommand::StartAgent(start(true, StartingPoint::Save(Agreed::default()))),
            "yes saves it and starts the session at {at:?}"
        );
        desk.deliver(
            CodeEvent::StartingPointSaved {
                folder: PROJECT.into(),
                files: 12,
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-new-agent-question").is_none());
            shown(window, "code-new-agent-saved", cx);
            assert!(label(window, "code-new-agent-saved").contains("garden (12 files)"));
        });
        desk.deliver(
            CodeEvent::Opened(agent("three", "Add a photo page", None)),
            cx,
        );
        desk.draw(cx, |window, _| {
            assert!(
                window.try_find("code-new-agent").is_none(),
                "the started session is shown at {at:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn a_file_with_a_password_in_it_is_left_out_until_it_is_ticked(cx: &mut TestAppContext) {
    for (at, mode) in SIZES.into_iter().zip([
        ThemeMode::Light,
        ThemeMode::Dark,
        ThemeMode::Light,
        ThemeMode::Dark,
    ]) {
        let desk = desk(cx, at);
        cx.update(|cx| Theme::change(mode, None, cx));
        start_beside_a_working_agent(&desk, cx);
        desk.drain();
        let found = vec!["config.js".to_owned(), "notes/keys.txt".to_owned()];
        desk.deliver(
            CodeEvent::StartingPointNeeded {
                start: start(true, StartingPoint::Ask),
                files: 12,
                private: 0,
                secret: found.clone(),
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            shown(window, "code-new-agent-question-words", cx);
            assert_eq!(label(window, "code-new-agent-question-words"), question(12));
            shown(window, "code-new-agent-secret-note", cx);
            assert_eq!(
                Some(label(window, "code-new-agent-secret-note")),
                secret_files::left_out_note(2),
                "at {at:?}"
            );
            // Each file is named. The keyboard reaches the first one before any answer.
            for (index, path) in found.iter().enumerate() {
                assert_eq!(
                    window.find(("code-new-agent-secret", index)).label(),
                    Some(format!("Include {path} anyway").as_str()),
                    "at {at:?}"
                );
            }
            window.press("tab", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find(("code-new-agent-secret", 0usize)).focused(),
                Some(true),
                "at {at:?}"
            );
            window.press("space", cx);
            window.render_frame(cx);
            assert_eq!(
                label(window, "code-new-agent-question-words"),
                question(13),
                "a ticked file is one of the files saved at {at:?}"
            );
            shown(window, "code-new-agent-answer-save", cx);
            window.click("code-new-agent-answer-save", cx);
        });
        let agreed = Agreed {
            left_out: vec!["notes/keys.txt".into()],
            included: vec!["config.js".into()],
        };
        let saved = start(true, StartingPoint::Save(agreed));
        assert_eq!(
            take(&desk.commands),
            CodeCommand::StartAgent(saved.clone()),
            "what was left out and what was ticked go with the yes at {at:?}"
        );
        // The folder changed meanwhile: asked once more, with the tick still there.
        desk.deliver(
            CodeEvent::StartingPointNeeded {
                start: saved,
                files: 12,
                private: 0,
                secret: vec![found[0].clone(), "late.js".into(), found[1].clone()],
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            shown(window, "code-new-agent-question-note", cx);
            assert_eq!(
                label(window, "code-new-agent-question-note"),
                secret_files::ASKED_AGAIN
            );
            assert_eq!(label(window, "code-new-agent-question-words"), question(13));
            shown(window, "code-new-agent-answer-save", cx);
            window.click("code-new-agent-answer-save", cx);
        });
        assert_eq!(
            take(&desk.commands),
            CodeCommand::StartAgent(start(
                true,
                StartingPoint::Save(Agreed {
                    left_out: vec!["late.js".into(), "notes/keys.txt".into()],
                    included: vec!["config.js".into()],
                })
            )),
            "at {at:?}"
        );
    }
}

#[gpui_kit::test]
fn escape_on_the_question_starts_nothing_and_keeps_the_words(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        start_beside_a_working_agent(&desk, cx);
        desk.drain();
        desk.deliver(
            CodeEvent::StartingPointNeeded {
                start: start(true, StartingPoint::Ask),
                files: 1,
                private: 0,
                secret: Vec::new(),
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            shown(window, "code-new-agent-question-words", cx);
            assert!(label(window, "code-new-agent-question-words").contains("(1 file)"));
            window.press("escape", cx);
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(
                window.try_find("code-new-agent-question").is_none()
                    && window.try_find("code-new-agent").is_some(),
                "the question closes and the page stays at {at:?}"
            );
            // The words are back in the box, and the keyboard with them.
            window.press("enter", cx);
        });
        assert!(
            desk.drain().iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::StartAgent(start)) if start.prompt == "Add a photo page"
            )),
            "nothing was lost at {at:?}"
        );
    }
}

#[gpui_kit::test]
fn a_busy_folder_that_cannot_be_copied_is_asked_about_not_remarked_on(cx: &mut TestAppContext) {
    let reason = "This folder holds more than 1 GB, which is too much to save as a starting point.";
    for at in SIZES {
        let desk = desk(cx, at);
        start_beside_a_working_agent(&desk, cx);
        desk.drain();
        desk.deliver(
            CodeEvent::CopyNotPossible {
                start: start(true, StartingPoint::Ask),
                reason: reason.into(),
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            shown(window, "code-new-agent-question-words", cx);
            assert_eq!(
                label(window, "code-new-agent-question-words"),
                BUSY_QUESTION
            );
            shown(window, "code-new-agent-question-note", cx);
            assert_eq!(label(window, "code-new-agent-question-note"), reason);
            assert!(
                window.try_find("code-error").is_none()
                    && window.try_find("code-new-agent-problem").is_none(),
                "the reason is said once, in the question, at {at:?}"
            );
            // Tab, Tab, Enter: wait.
            window.press("tab", cx);
            window.press("tab", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("code-new-agent-answer-wait").focused(),
                Some(true)
            );
            window.press("enter", cx);
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("code-new-agent-question").is_none());
        });
        assert!(
            !desk
                .drain()
                .iter()
                .any(|command| matches!(command, Command::Code(CodeCommand::StartAgent(_)))),
            "waiting starts nothing at {at:?}"
        );
        // Sovra knows now that this folder cannot be copied: Start asks at once,
        // before anything is sent, and Start anyway starts it there.
        desk.draw(cx, |window, cx| {
            shown(window, "code-new-agent-copy-hint", cx);
            assert!(label(window, "code-new-agent-copy-hint").contains("Sovra asks before"));
            shown(window, "code-new-agent-start", cx);
            window.click("code-new-agent-start", cx);
            window.render_frame(cx);
            shown(window, "code-new-agent-question-words", cx);
            assert_eq!(
                label(window, "code-new-agent-question-words"),
                BUSY_QUESTION
            );
        });
        assert!(
            !desk
                .drain()
                .iter()
                .any(|command| matches!(command, Command::Code(CodeCommand::StartAgent(_)))),
            "asked before anything starts at {at:?}"
        );
        desk.draw(cx, |window, cx| {
            window.press("tab", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("code-new-agent-answer-without-copy").focused(),
                Some(true)
            );
            window.press("enter", cx);
        });
        assert_eq!(
            take(&desk.commands),
            CodeCommand::StartAgent(start(false, StartingPoint::Ask)),
            "Start anyway starts it in the same folder at {at:?}"
        );
    }
}

#[gpui_kit::test]
fn another_folder_opens_the_chooser_on_the_first_press(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        open_new_agent(&desk, cx);
        desk.draw(cx, |window, cx| {
            shown(window, "code-new-agent-folder", cx);
            window.click("code-new-agent-folder", cx);
            window.render_frame(cx);
        });
        assert!(
            cx.did_prompt_for_paths(),
            "one press opens the folder chooser at {at:?}"
        );
        // Nothing chosen there: the path can still be typed.
        cx.simulate_path_prompt_response(|_| None);
        settle(cx);
        desk.draw(cx, |window, cx| {
            shown(window, "code-new-agent-path", cx);
        });
    }
}

#[gpui_kit::test]
fn sign_in_stands_over_an_agent_whose_helper_is_signed_out(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        let hint = ENGINES[0].sign_in_hint;
        assert_eq!(ENGINES[0].id, "claude");
        assert!(!hint.contains("Plugins"), "{hint}");
        // Agent one is done by Claude, and its request was turned away.
        desk.deliver(
            CodeEvent::TurnEnded {
                session_id: "one".into(),
                error: Some(hint.into()),
                undoable: false,
            },
            cx,
        );
        desk.deliver(
            CodeEvent::EngineSignIn {
                engine: "claude".into(),
                sign_in: Some(EngineSignIn::Needed),
            },
            cx,
        );
        // Codex is signed out too, but the open agent does not use it.
        desk.deliver(
            CodeEvent::EngineSignIn {
                engine: "codex".into(),
                sign_in: Some(EngineSignIn::Needed),
            },
            cx,
        );
        desk.drain();
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            let button = window.find("code-sign-in-claude");
            let page = window.find("code-workspace").bounds();
            assert!(
                button.visible()
                    && button.bounds().left() >= page.left()
                    && button.bounds().right() <= page.right() + px(1.),
                "the button is on the page at {at:?}: {:?} in {page:?}",
                button.bounds()
            );
            assert_eq!(label(window, "code-sign-in-claude"), "Sign in to Claude");
            assert_eq!(label(window, "code-sign-in-words-claude"), hint);
            assert!(window.try_find("code-sign-in-codex").is_none());
            window.click("code-sign-in-claude", cx);
        });
        assert!(
            matches!(
                take(&desk.commands),
                CodeCommand::SignInEngine { engine, .. } if engine == "claude"
            ),
            "at {at:?}"
        );
        // Signed in through Claude itself: nothing is left over the agent.
        desk.deliver(
            CodeEvent::EngineSignIn {
                engine: "claude".into(),
                sign_in: Some(EngineSignIn::Working),
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(label(window, "code-sign-in-words-claude").contains("Signing in to Claude"));
            assert!(window.try_find("code-sign-in-claude").is_none());
            // The page in the browser may be gone: the waiting can be stopped.
            let stop = window.find("code-sign-in-stop-claude");
            let page = window.find("code-workspace").bounds();
            assert!(
                stop.visible() && stop.bounds().right() <= page.right() + px(1.),
                "Stop is on the page at {at:?}"
            );
            assert_eq!(
                label(window, "code-sign-in-stop-claude"),
                "Stop signing in to Claude"
            );
            window.click("code-sign-in-stop-claude", cx);
        });
        assert_eq!(
            take(&desk.commands),
            CodeCommand::CancelSignIn {
                engine: "claude".into()
            },
            "at {at:?}"
        );
        // The login command ended without signing anybody in: it says so, and
        // the button is there to try again.
        desk.deliver(
            CodeEvent::EngineSignIn {
                engine: "claude".into(),
                sign_in: Some(EngineSignIn::Failed(SIGN_IN_ENDED_EARLY.into())),
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert_eq!(
                label(window, "code-sign-in-words-claude"),
                "Signing in to Claude didn't work: its sign-in ended before it was finished. Press Sign in to try again."
            );
            assert_eq!(label(window, "code-sign-in-claude"), "Sign in to Claude");
        });
        desk.deliver(
            CodeEvent::EngineSignIn {
                engine: "claude".into(),
                sign_in: None,
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-sign-in-words-claude").is_none());
        });
    }
}

#[gpui_kit::test]
fn the_helper_skill_typed_in_code_opens_a_helpers_sign_in(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[1]);
    desk.deliver(
        CodeEvent::EngineSignIn {
            engine: "codex".into(),
            sign_in: Some(EngineSignIn::Needed),
        },
        cx,
    );
    desk.drain();
    desk.draw(cx, |window, cx| {
        window.click("code-draft", cx);
        window.input("/coding-helper sign in Codex", cx);
        window.click("code-send", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("code-new-agent-helper-codex").is_some(),
            "the sign-in is shown where a session is started"
        );
    });
    let sent = desk.drain();
    assert!(
        sent.iter().any(|command| matches!(
            command,
            Command::Code(CodeCommand::SignInEngine { engine, .. }) if engine == "codex"
        )),
        "{sent:?}"
    );
    assert!(
        !sent
            .iter()
            .any(|command| matches!(command, Command::Code(CodeCommand::Send { .. }))),
        "the words are a choice, never a request for the agent: {sent:?}"
    );
}

#[gpui_kit::test]
fn a_question_about_a_start_is_never_missed_or_dropped(cx: &mut TestAppContext) {
    let second = || AgentStart {
        prompt: "Add a contact page".into(),
        ..start(true, StartingPoint::Ask)
    };
    for at in SIZES {
        let desk = desk(cx, at);
        start_beside_a_working_agent(&desk, cx);
        desk.drain();
        // The person goes to watch the agents while the files are counted.
        desk.draw(cx, |window, cx| {
            show_all(window, cx);
            assert!(
                window.try_find("code-new-agent").is_none(),
                "they left New session at {at:?}"
            );
        });
        // Two starts come back with a question, one after the other.
        desk.deliver(
            CodeEvent::StartingPointNeeded {
                start: start(true, StartingPoint::Ask),
                files: 12,
                private: 0,
                secret: Vec::new(),
            },
            cx,
        );
        desk.deliver(
            CodeEvent::StartingPointNeeded {
                start: second(),
                files: 12,
                private: 0,
                secret: Vec::new(),
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find("code-new-agent").is_some(),
                "the question comes to the person at {at:?}"
            );
            shown(window, "code-new-agent-question-words", cx);
            assert_eq!(label(window, "code-new-agent-question-words"), question(12));
            // The first is answered: start it without a copy.
            shown(window, "code-new-agent-answer-without-copy", cx);
            window.click("code-new-agent-answer-without-copy", cx);
            window.render_frame(cx);
        });
        assert_eq!(
            take(&desk.commands),
            CodeCommand::StartAgent(start(false, StartingPoint::Ask)),
            "at {at:?}"
        );
        // The second was kept and is asked next; the first agent opening does not
        // sweep it away.
        desk.deliver(
            CodeEvent::Opened(agent("three", "Add a photo page", None)),
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            shown(window, "code-new-agent-question-words", cx);
            shown(window, "code-new-agent-answer-save", cx);
            window.click("code-new-agent-answer-save", cx);
            window.render_frame(cx);
            assert!(window.try_find("code-new-agent-question").is_none());
        });
        assert_eq!(
            take(&desk.commands),
            CodeCommand::StartAgent(AgentStart {
                starting_point: StartingPoint::Save(Agreed::default()),
                ..second()
            }),
            "the second start's words were not lost at {at:?}"
        );
    }
}

#[gpui_kit::test]
fn new_agent_shows_the_same_distinct_folder_as_the_project_list(cx: &mut TestAppContext) {
    let mut north = numbered(1, "north", "Catalog", None);
    north.folder = "/home/sam/work/clients/north/shop".into();
    let mut south = numbered(2, "south", "Search", None);
    south.folder = "/home/sam/work/clients/south/shop".into();
    let desk = desk_with(cx, SIZES[2], &[north, south]);
    open_new_agent(&desk, cx);
    desk.draw(cx, |window, _| {
        assert_eq!(
            label(window, "code-new-agent-project"),
            "Project: north/shop"
        );
    });
}

#[gpui_kit::test]
fn switching_project_in_new_agent_uses_its_own_helper_and_permissions(cx: &mut TestAppContext) {
    let mut first = numbered(1, "one", "Catalog", Some("claude"));
    first.mode = PermissionMode::Auto;
    let mut second = numbered(2, "two", "Search", Some("codex"));
    second.folder = "/projects/shop".into();
    let desk = desk_with(cx, SIZES[2], &[first, second]);
    open_new_agent(&desk, cx);
    desk.draw(cx, |window, cx| {
        window.input("Add a photo page", cx);
        window.click("code-new-agent-screen", cx);
        window.render_frame(cx);
        assert_eq!(
            label(window, "code-new-agent-mode"),
            "How much it asks first: Auto"
        );
        window.click("code-new-agent-project", cx);
        window.render_frame(cx);
        window.input("shop", cx);
        window.render_frame(cx);
        window.press("enter", cx);
    });
    desk.draw(cx, |window, cx| {
        assert_eq!(label(window, "code-new-agent-project"), "Project: shop");
        assert_eq!(
            label(window, "code-new-agent-mode"),
            "How much it asks first: Ask first"
        );
        window.click("code-new-agent-start", cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::StartAgent(AgentStart {
            folder: "/projects/shop".into(),
            engine: Some("codex".into()),
            surface: sovra_core::code::Surface::Transcript,
            ..start(false, StartingPoint::Ask)
        })
    );
}

#[gpui_kit::test]
fn picking_a_new_folder_does_not_carry_auto_or_an_external_helper(cx: &mut TestAppContext) {
    let mut first = numbered(1, "one", "Catalog", Some("claude"));
    first.mode = PermissionMode::Auto;
    let desk = desk_with(cx, SIZES[2], &[first]);
    open_new_agent(&desk, cx);
    desk.draw(cx, |window, cx| {
        window.input("Add a photo page", cx);
        window.click("code-new-agent-folder", cx);
    });
    cx.simulate_path_prompt_response(|_| Some(vec!["/projects/new".into()]));
    settle(cx);
    desk.draw(cx, |window, cx| {
        assert_eq!(
            label(window, "code-new-agent-mode"),
            "How much it asks first: Ask first"
        );
        window.click("code-new-agent-start", cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::StartAgent(AgentStart {
            folder: "/projects/new".into(),
            ..start(false, StartingPoint::Ask)
        })
    );
}

#[gpui_kit::test]
fn helper_discovery_keeps_the_mode_and_helper_chosen_for_this_project(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[2]);
    open_new_agent(&desk, cx);
    desk.draw(cx, |window, cx| {
        window.input("Add a photo page", cx);
        window.click("code-new-agent-who-codex", cx);
        window.render_frame(cx);
        window.click("code-new-agent-screen", cx);
        window.render_frame(cx);
        window.click("code-new-agent-mode", cx);
        window.render_frame(cx);
        window.input("Plan only", cx);
        window.render_frame(cx);
        window.press("enter", cx);
    });
    desk.deliver(
        CodeEvent::EnginesFound {
            engines: vec!["claude".into(), "codex".into(), "grok".into()],
        },
        cx,
    );
    desk.draw(cx, |window, cx| {
        assert_eq!(
            label(window, "code-new-agent-mode"),
            "How much it asks first: Plan only"
        );
        window.click("code-new-agent-start", cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::StartAgent(AgentStart {
            mode: PermissionMode::Plan,
            engine: Some("codex".into()),
            surface: sovra_core::code::Surface::Transcript,
            ..start(false, StartingPoint::Ask)
        })
    );
}

fn started(desk: &Desk) -> Vec<String> {
    desk.drain()
        .into_iter()
        .filter_map(|command| match command {
            Command::Code(CodeCommand::StartAgent(start)) => Some(start.prompt),
            _ => None,
        })
        .collect()
}

/// Enter in the box of New agent starts a session. So words that a press put there, or
/// that were left there, are not started by the same Enter held a little long.
#[gpui_kit::test]
fn enter_pressed_twice_starts_no_session_that_nobody_read(cx: &mut TestAppContext) {
    for at in SIZES {
        // The shortcut, sent from the chat.
        let desk = desk(cx, at);
        desk.draw(cx, |window, cx| {
            window.click("nav-chat", cx);
            window.render_frame(cx);
            window.click("chat-composer-input", cx);
            window.input("/new-agent Add a photo page", cx);
        });
        enter_twice(&desk, cx);
        assert_eq!(started(&desk), Vec::<String>::new(), "at {at:?}");
        desk.draw(cx, |window, cx| {
            shown(window, "code-new-agent-prompt", cx);
            assert_eq!(
                label(window, "code-new-agent-prompt"),
                "What the new session should do",
                "a screen reader hears where it is at {at:?}"
            );
            // The next Tab goes into the box, and there Enter starts it.
            window.press("tab", cx);
        });
        desk.draw(cx, |window, cx| window.press("enter", cx));
        assert_eq!(started(&desk), ["Add a photo page"], "at {at:?}");

        // The button, with a request still waiting in the box.
        open_new_agent(&desk, cx);
        desk.draw(cx, |window, cx| {
            window.input("Mend the menu", cx);
            show_all(window, cx);
        });
        tab_to(&desk, "code-agents-new", cx);
        enter_twice(&desk, cx);
        assert_eq!(started(&desk), Vec::<String>::new(), "at {at:?}");
        // Somebody who types on is in the box.
        desk.draw(cx, |window, cx| window.input(", please", cx));
        desk.draw(cx, |window, cx| window.press("enter", cx));
        assert_eq!(started(&desk), ["Mend the menu, please"], "at {at:?}");
    }
}

/// The folder's box starts a session as well, and it keeps the folder of before.
#[gpui_kit::test]
fn enter_pressed_twice_on_another_folder_starts_nothing(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        open_new_agent(&desk, cx);
        desk.draw(cx, |window, cx| {
            window.input("Mend the menu", cx);
            shown(window, "code-new-agent-folder", cx);
            window.click("code-new-agent-folder", cx);
        });
        cx.simulate_path_prompt_response(|_| Some(vec!["/projects/new".into()]));
        settle(cx);
        desk.draw(cx, |window, cx| {
            shown(window, "code-new-agent-known", cx);
            window.click("code-new-agent-known", cx);
        });
        tab_to(&desk, "code-new-agent-folder", cx);
        enter_twice(&desk, cx);
        assert_eq!(started(&desk), Vec::<String>::new(), "at {at:?}");
    }
}

/// **Wait** gives the words back. A second Enter must not ask the same again.
#[gpui_kit::test]
fn enter_pressed_twice_on_an_answer_starts_nothing(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        start_beside_a_working_agent(&desk, cx);
        desk.drain();
        desk.deliver(
            CodeEvent::CopyNotPossible {
                start: start(true, StartingPoint::Ask),
                reason: "This folder is too large to copy.".into(),
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            shown(window, "code-new-agent-question", cx);
        });
        tab_to(&desk, "code-new-agent-answer-wait", cx);
        enter_twice(&desk, cx);
        assert_eq!(started(&desk), Vec::<String>::new(), "at {at:?}");
        desk.draw(cx, |window, _| {
            assert!(
                window.try_find("code-new-agent-question").is_none(),
                "the question came again at {at:?}"
            );
        });
    }
}

/// The request is written in the drawing's pill: its "New session" chip and
/// the round arrow that starts it stay inside, level with the last line of a
/// box that is three lines tall.
#[gpui_kit::test]
fn the_request_box_is_the_pill_with_its_chip_and_arrow_on_the_last_line(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let desk = desk(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            open_new_agent(&desk, cx);
            desk.drain();
            desk.draw(cx, |window, cx| {
                shown(window, "code-new-agent-prompt", cx);
                let rem = window.rem_size();
                let pill = window.find("code-new-agent-box").bounds();
                let chip = window.find("code-new-agent-chip").bounds();
                let field = window.find("code-new-agent-prompt").bounds();
                let send = window.find("code-new-agent-send").bounds();
                assert_eq!(label(window, "code-new-agent-chip"), "New session");
                assert_eq!(label(window, "code-new-agent-send"), "Start");
                for (name, part) in [("chip", chip), ("field", field), ("arrow", send)] {
                    assert!(
                        part.left() >= pill.left() - px(1.)
                            && part.right() <= pill.right() + px(1.)
                            && part.top() >= pill.top() - px(1.)
                            && part.bottom() <= pill.bottom() + px(1.),
                        "the {name} is inside the pill at {at:?}: {part:?} in {pill:?}"
                    );
                }
                assert!(
                    field.size.width >= rem * 5.,
                    "there is room to type at {at:?}: {field:?}"
                );
                assert!(
                    field.size.height > send.size.height,
                    "the box is a few lines tall for a task at {at:?}: {field:?}"
                );
                assert!(
                    pill.bottom() - send.bottom() < rem,
                    "the arrow is on the last line at {at:?}: {send:?} in {pill:?}"
                );
                assert!(
                    chip.bottom() <= send.bottom() + px(1.),
                    "the chip is level with the arrow or over the words at {at:?}: {chip:?}"
                );
                assert_eq!(
                    window.find("code-new-agent-send").disabled(),
                    Some(true),
                    "nothing to start yet at {at:?}"
                );
                // The labelled Start under the form is still the one the choices
                // lead to.
                assert!(
                    window.try_find("code-new-agent-start").is_some(),
                    "at {at:?}"
                );
            });
        }
    }
}
