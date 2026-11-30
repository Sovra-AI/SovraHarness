//! A failed native picker must leave a usable route into the same project service.

use super::*;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{TestAppContext, size};
use sovra_runtime::Client;

#[gpui_kit::test]
fn configured_project_enters_an_editor_workspace_after_explicit_setup(cx: &mut TestAppContext) {
    let (client, _commands, events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let window_size = cx.update(|cx| {
        let layout = design::tokens(cx).layout;
        size(layout.window_width, layout.window_max_height)
    });
    let window = cx.open_window(window_size, |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Code, cx);
            shell
        });
        Root::new(shell, window, cx)
    });
    let session = CodeSessionSummary {
        id: "ready-project".into(),
        title: "Ready project".into(),
        folder: "/test/ready-project".into(),
        mode: PermissionMode::AcceptEdits,
        model: Some(ModelKey {
            connection_id: "configured-provider".into(),
            model_id: "coding-model".into(),
        }),
        draft: String::new(),
        archived: false,
        device: None,
    };
    for event in [
        CodeEvent::Loaded {
            sessions: vec![session.clone()],
            sandboxed: false,
        },
        CodeEvent::Opened(session),
    ] {
        events
            .send_blocking(sovra_core::Event::Code(event))
            .unwrap();
    }
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("code-send").is_none(),
            "setup must not show the coding conversation yet"
        );
        assert!(window.find("code-model").visible());
        assert!(window.find("code-enter-environment").visible());
        window.click("code-enter-environment", cx);
    })
    .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("code-files").visible());
        assert!(window.find("code-editor-pane").visible());
        assert!(window.find("code-helper-pane").visible());
        assert!(window.find("code-send").visible());
        assert_eq!(window.find("code-send").disabled(), Some(true));
    })
    .unwrap();
}

#[gpui_kit::test]
fn native_picker_failure_preserves_path_entry_and_can_retry(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let mut owner = None;
    let mut view = None;
    let window_size = cx.update(|cx| {
        let layout = design::tokens(cx).layout;
        size(layout.window_width, layout.window_max_height)
    });
    let window = cx.open_window(window_size, |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        let code = cx.new(|cx| CodeView::new(shell.downgrade(), window, cx));
        owner = Some(shell);
        view = Some(code.clone());
        Root::new(code, window, cx)
    });
    let view = view.unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |view, cx| {
            view.picking = true;
            view.folder_chosen(Err(()), cx);
        });
        window.render_frame(cx);
        assert!(window.find("code-folder-path").visible());
        assert_eq!(window.find("code-open-folder-path").disabled(), Some(true));
        window.click("code-folder-path", cx);
        window.input("/test/Thai garden 🌱", cx);
        window.click("code-retry", cx);
    })
    .unwrap();
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| None);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    assert!(
        commands.try_recv().is_err(),
        "cancelling must not open a session"
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            view.read(cx).folder_path.read(cx).value().as_ref(),
            "/test/Thai garden 🌱"
        );
        assert!(!view.read(cx).picking);
        window.click("code-open-folder-path", cx);
    })
    .unwrap();
    assert!(
        matches!(commands.try_recv().unwrap(), Command::Code(CodeCommand::Open { folder }) if folder == "/test/Thai garden 🌱")
    );
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
    drop(owner);
}

#[gpui_kit::test]
fn sending_clears_the_persisted_draft_and_allows_the_same_prompt_again(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let mut owner = None;
    let mut view = None;
    let window_size = cx.update(|cx| {
        let layout = design::tokens(cx).layout;
        size(layout.window_width, layout.window_max_height)
    });
    let window = cx.open_window(window_size, |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        let code = cx.new(|cx| CodeView::new(shell.downgrade(), window, cx));
        owner = Some(shell);
        view = Some(code.clone());
        Root::new(code, window, cx)
    });
    let view = view.unwrap();
    let session = CodeSessionSummary {
        id: "draft".into(),
        title: "Draft".into(),
        folder: "/test".into(),
        mode: PermissionMode::Manual,
        model: None,
        draft: "Fix the test".into(),
        archived: false,
        device: None,
    };
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |view, cx| {
            view.draft(&session, window, cx);
            view.submit(&session.id, session.draft.clone(), window, cx);
            assert!(view.drafts[&session.id].input.read(cx).value().is_empty());
        });
    })
    .unwrap();
    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|c| match c {
            Command::Code(c) => Some(c),
            _ => None,
        })
        .collect();
    assert_eq!(
        sent,
        vec![
            CodeCommand::Send {
                session_id: session.id.clone(),
                prompt: session.draft.clone()
            },
            CodeCommand::SaveDraft {
                session_id: session.id.clone(),
                draft: String::new()
            },
        ]
    );
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |view, cx| {
            let input = view.drafts[&session.id].input.clone();
            input.update(cx, |input, cx| {
                input.set_value(session.draft.clone(), window, cx);
                cx.emit(InputEvent::Change);
            });
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        matches!(commands.try_recv().unwrap(), Command::Code(CodeCommand::SaveDraft { draft, .. }) if draft == session.draft)
    );
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
    drop(owner);
}

#[gpui_kit::test]
fn a_request_carried_from_chat_is_saved_once_when_the_composer_opens(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let mut owner = None;
    let mut view = None;
    let window_size = cx.update(|cx| {
        let layout = design::tokens(cx).layout;
        size(layout.window_width, layout.window_max_height)
    });
    let window = cx.open_window(window_size, |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        let code = cx.new(|cx| CodeView::new(shell.downgrade(), window, cx));
        owner = Some(shell);
        view = Some(code.clone());
        Root::new(code, window, cx)
    });
    let view = view.unwrap();
    let session = CodeSessionSummary {
        id: "carried".into(),
        title: "Carried request".into(),
        folder: "/test".into(),
        mode: PermissionMode::Manual,
        model: None,
        draft: String::new(),
        archived: false,
        device: None,
    };
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |view, cx| {
            view.prefill("Fix the calendar".into(), cx);
            let snapshot = view.snapshot(cx);
            let _ = view.composer(&session, &snapshot, None, window, cx);
            let _ = view.composer(&session, &snapshot, None, window, cx);
            assert_eq!(
                view.drafts[&session.id].input.read(cx).value().as_str(),
                "Fix the calendar"
            );
        });
    })
    .unwrap();
    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|c| match c {
            Command::Code(c) => Some(c),
            _ => None,
        })
        .collect();
    assert_eq!(
        sent,
        vec![CodeCommand::SaveDraft {
            session_id: session.id,
            draft: "Fix the calendar".into()
        }]
    );
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
    drop(owner);
}
