//! Exercise the same composer as typed requests and Skills examples.
use super::*;

#[gpui_kit::test]
fn choosing_a_project_keeps_the_entire_note_until_reviewed(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let (shell, window) = open(cx, viewport(1280., 820.));
    cx.update_window(window.into(), |_, window, cx| {
        project_list(&shell, cx);
        draft(&shell, "/note Budget: €500\nKeep the receipt", window, cx);
        shell.update(cx, |s, cx| s.submit_composer(window, cx));
        window.render_frame(cx);
        assert_eq!(shell.read(cx).composer_input.read(cx).cursor(), 1);
        assert!(window.find("project-mention-menu").visible());
        window.click(("project-mention", 1usize), cx);
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).composer_input.read(cx).value().as_ref(),
            "@project Kitchen refit: Add note Budget: €500\nKeep the receipt",
        );
        assert!(shell.read(cx).state.chat_project().is_none());
        assert!(
            !sent(&commands)
                .iter()
                .any(|c| matches!(c, Command::RunPrompt { .. }))
        );
        shell.update(cx, |s, cx| s.submit_composer(window, cx));
    })
    .unwrap();
    check_prompt(&commands, "two", "Add note Budget: €500\nKeep the receipt");
}

fn check_prompt(commands: &async_channel::Receiver<Command>, project: &str, expected: &str) {
    let prompts = sent(commands)
        .into_iter()
        .filter_map(|command| match command {
            Command::RunPrompt {
                prompt, context, ..
            } => {
                assert_eq!(context.unwrap().expected_project(), Some(project));
                Some(prompt)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(prompts, [expected]);
}

#[gpui_kit::test]
fn shortcut_first_uses_the_selected_destination(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let (shell, window) = open(cx, viewport(1280., 820.));
    cx.update_window(window.into(), |_, window, cx| {
        project_list(&shell, cx);
        draft(&shell, "/note @test to meeting Weekly: Done", window, cx);
        shell.update(cx, |s, cx| s.submit_composer(window, cx));
    })
    .unwrap();
    check_prompt(&commands, "one", "Add note to meeting Weekly: Done");
}

#[gpui_kit::test]
fn mention_first_uses_the_selected_destination(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let (shell, window) = open(cx, viewport(1280., 820.));
    cx.update_window(window.into(), |_, window, cx| {
        project_list(&shell, cx);
        draft(&shell, "@test /todo Call Malik tomorrow at 9am", window, cx);
        shell.update(cx, |s, cx| s.submit_composer(window, cx));
    })
    .unwrap();
    check_prompt(&commands, "one", "Add todo to Call Malik tomorrow at 9am");
}

#[gpui_kit::test]
fn bad_shortcuts_keep_private_text_out_of_ordinary_chat(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let (shell, window) = open(cx, viewport(1280., 820.));
    cx.update_window(window.into(), |_, window, cx| {
        project_list(&shell, cx);
        for text in [
            "/note @Missing private",
            "/record @test in secret",
            "/todo @test one\ntwo",
        ] {
            draft(&shell, text, window, cx);
            shell.update(cx, |s, cx| s.submit_composer(window, cx));
            assert!(shell.read(cx).skill_menu.notice.is_some());
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                text
            );
        }
        draft(&shell, "@test /note @Kitchen refit private", window, cx);
        shell.update(cx, |s, cx| s.submit_composer(window, cx));
        assert!(shell.read(cx).skill_menu.notice.is_some());
        assert_eq!(shell.read(cx).state.chat_project().unwrap().id, "one");
    })
    .unwrap();
    assert!(
        !sent(&commands)
            .iter()
            .any(|c| matches!(c, Command::RunPrompt { .. }))
    );
}

#[gpui_kit::test]
fn bare_note_keeps_a_visible_hint_and_help_needs_only_one_submit(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let (shell, window) = open(cx, viewport(1280., 820.));
    cx.update_window(window.into(), |_, window, cx| {
        project_list(&shell, cx);
        draft(&shell, "@test add new note", window, cx);
        shell.update(cx, |s, cx| s.submit_composer(window, cx));
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).composer_input.read(cx).value().as_ref(),
            "Add note: "
        );
        assert!(window.find("skill-command-notice").visible());
        assert!(
            !sent(&commands)
                .iter()
                .any(|cmd| matches!(cmd, Command::RunPrompt { .. }))
        );
        draft(&shell, "/project-help", window, cx);
    })
    .unwrap();
    cx.simulate_keystrokes(window.into(), "enter");
    check_prompt(&commands, "one", "Project commands");
}
