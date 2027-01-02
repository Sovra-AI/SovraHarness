//! **Open** on a paired phone: the session comes in front in the window, as it does
//! when it is chosen there. What has to be left at the computer stays in front.
use super::*;
use sovra_core::code::starting_point::StartingPoint;

/// What the runtime tells the window when a phone opens `session`.
fn phone_opens(desk: &Desk, session: CodeSessionSummary, cx: &mut TestAppContext) {
    desk.deliver(
        CodeEvent::OpenedByPhone {
            session_id: session.id.clone(),
        },
        cx,
    );
    desk.deliver(CodeEvent::Opened(session), cx);
}

fn tests_session() -> CodeSessionSummary {
    numbered(2, "two", "Write the tests", Some("codex"))
}

fn conversation_shows(desk: &Desk, cx: &mut TestAppContext) -> bool {
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        window.try_find("code-composer").is_some()
    })
}

#[gpui_kit::test]
fn a_session_opened_from_a_phone_comes_in_front_of_every_page(cx: &mut TestAppContext) {
    for at in SIZES {
        for page in [
            "code-git-map",
            "code-agents-open",
            "code-new-agent-open",
            "code-new",
        ] {
            let desk = two_projects(cx, at);
            let left = desk.draw(cx, |window, cx| {
                if page == "code-new" {
                    open_list(window, cx);
                }
                // A small window has no New session button in the bar.
                if window.try_find(page).is_none() {
                    return false;
                }
                window.click(page, cx);
                window.render_frame(cx);
                true
            });
            if !left {
                continue;
            }
            assert!(!conversation_shows(&desk, cx), "{page} {at:?}");
            // A session that opens on its own still leaves the page alone.
            desk.deliver(CodeEvent::Opened(tests_session()), cx);
            assert!(!conversation_shows(&desk, cx), "{page} {at:?}");
            phone_opens(&desk, tests_session(), cx);
            assert!(conversation_shows(&desk, cx), "{page} {at:?}");
        }
    }
}

#[gpui_kit::test]
fn a_phone_opens_a_session_of_another_project(cx: &mut TestAppContext) {
    let desk = two_projects(cx, SIZES[2]);
    desk.draw(cx, show_overview);
    phone_opens(&desk, in_recipes(3, "soup", "Add a soup page"), cx);
    assert!(conversation_shows(&desk, cx));
}

/// A press that came to nothing is forgotten: the same session opening later, on its
/// own, does not turn a page.
#[gpui_kit::test]
fn a_session_that_could_not_open_turns_no_page_later(cx: &mut TestAppContext) {
    let desk = two_projects(cx, SIZES[1]);
    desk.draw(cx, show_overview);
    desk.deliver(
        CodeEvent::OpenedByPhone {
            session_id: "two".into(),
        },
        cx,
    );
    desk.deliver(CodeEvent::Error("The folder is gone.".into()), cx);
    desk.deliver(CodeEvent::Opened(tests_session()), cx);
    assert!(!conversation_shows(&desk, cx));
}

#[gpui_kit::test]
fn a_phone_leaves_a_private_session_and_the_terminal_in_front(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = two_projects(cx, at);
        desk.deliver(from_terminals(), cx);
        desk.draw(cx, |window, cx| {
            show_overview(window, cx);
            choose_provider(window, "Claude Code", cx);
            reveal(window, "code-agents", "code-terminal-row-claude-42", cx);
            window.click("code-terminal-row-claude-42", cx);
            reveal(window, "code-agents", "code-private-approval-step-1", cx);
        });
        phone_opens(&desk, tests_session(), cx);
        assert!(!conversation_shows(&desk, cx), "{at:?}");
        desk.draw(cx, |window, _| {
            assert!(
                window.try_find("code-private-approval-step-1").is_some(),
                "the approval is still in front at {at:?}"
            );
        });
    }
    let desk = two_projects(cx, SIZES[1]);
    desk.draw(cx, |window, cx| {
        window.click("code-terminal-tab", cx);
        window.render_frame(cx);
        window.click("code-console-full", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-private-terminal-page").is_some());
    });
    phone_opens(&desk, tests_session(), cx);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("code-private-terminal-page").is_some());
    });
}

/// The session was asked for, and Sovra has to know something before it starts:
/// nothing else would say that it has not.
#[gpui_kit::test]
fn a_phone_leaves_an_open_question_in_front(cx: &mut TestAppContext) {
    let desk = two_projects(cx, SIZES[1]);
    desk.deliver(
        CodeEvent::StartingPointNeeded {
            start: AgentStart {
                name: None,
                create_folder: false,
                feature: None,
                folder: PROJECT.into(),
                prompt: "Add a photo page".into(),
                engine: None,
                mode: PermissionMode::Manual,
                own_copy: true,
                starting_point: StartingPoint::Ask,
                surface: sovra_core::code::Surface::Transcript,
                engine_model: None,
            },
            files: 12,
            private: 0,
            secret: Vec::new(),
        },
        cx,
    );
    phone_opens(&desk, tests_session(), cx);
    assert!(!conversation_shows(&desk, cx));
    desk.draw(cx, |window, _| {
        assert!(window.try_find("code-new-agent-question").is_some());
    });
}

/// A request from chat that waits for its new project would go to the session that
/// comes in front, so none does until the person chose where it is saved.
#[gpui_kit::test]
fn a_phone_never_hands_a_waiting_request_to_another_session(cx: &mut TestAppContext) {
    let (desk, shell) = desk_and_shell(
        cx,
        SIZES[1],
        &[
            numbered(1, "one", "Fix the login page", Some("claude")),
            tests_session(),
        ],
    );
    desk.events
        .send_blocking(Event::Skills(sovra_core::skills::SkillEvent::Loaded {
            skills: sovra_core::skills::builtin_skills(),
            issues: Vec::new(),
        }))
        .expect("the shell receives events");
    settle(cx);
    cx.update_window(desk.window, |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("Build a website for our garden club", window, cx);
            shell.submit_composer(window, cx);
        });
    })
    .expect("the window is open");
    settle(cx);
    let waits = |desk: &Desk, cx: &mut TestAppContext| {
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            window.try_find("code-carried").is_some()
        })
    };
    assert!(waits(&desk, cx), "the request waits on the Start page");
    desk.drain();
    phone_opens(&desk, tests_session(), cx);
    assert!(waits(&desk, cx), "it still waits there");
    // Nor from a page the person went to look at meanwhile.
    desk.draw(cx, |window, cx| window.click("code-git-map", cx));
    phone_opens(&desk, tests_session(), cx);
    assert!(!conversation_shows(&desk, cx));
    assert!(
        !desk
            .drain()
            .iter()
            .any(|command| matches!(command, Command::Code(CodeCommand::Send { .. }))),
        "nobody was sent the request"
    );
}
