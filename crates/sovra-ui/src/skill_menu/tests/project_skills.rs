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
    check_prompt(&commands, "one", "Add a task to Call Malik tomorrow at 9am");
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
fn note_help_stages_an_editable_shortcut_in_the_selected_project(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let (shell, window) = open(cx, viewport(1280., 820.));
    cx.update_window(window.into(), |_, window, cx| {
        project_list(&shell, cx);
        draft(&shell, "@test /note", window, cx);
        shell.update(cx, |s, cx| s.submit_composer(window, cx));
        window.render_frame(cx);
        assert!(window.find("chat-skill-help").visible());
        window.click("help-use-skill", cx);
        window.render_frame(cx);
        assert!(window.find("composer-skill-placeholder").visible());
        assert_eq!(
            shell.read(cx).composer_input.read(cx).value().as_ref(),
            "/note "
        );
        assert!(
            !sent(&commands)
                .iter()
                .any(|c| matches!(c, Command::RunPrompt { .. }))
        );
        window.input("Delivery is included", cx);
        shell.update(cx, |s, cx| s.submit_composer(window, cx));
    })
    .unwrap();
    check_prompt(&commands, "one", "Add note Delivery is included");
}

#[gpui_kit::test]
fn recording_help_opens_the_consent_step_only(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let (shell, window) = open(cx, viewport(1280., 820.));
    cx.update_window(window.into(), |_, window, cx| {
        project_list(&shell, cx);
        draft(&shell, "@test /record", window, cx);
        shell.update(cx, |s, cx| s.submit_composer(window, cx));
        window.render_frame(cx);
        assert!(window.find("chat-skill-help").visible());
        assert!(window.try_find("record-options").is_none());
        assert!(window.try_find("help-use-skill").is_none());
        assert_eq!(
            window.find("help-open-action").label(),
            Some("Review recording options")
        );
        window.click("help-open-action", cx);
    })
    .unwrap();
    // Opening a panel from chat rechecks its project after the submit handler returns.
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).state.active_tab, NavTab::Projects);
        assert!(window.find("record-consent").visible());
        assert!(window.find("record-start").visible());
    })
    .unwrap();
    assert!(!sent(&commands).iter().any(|c| matches!(
        c,
        Command::RunPrompt { .. }
            | Command::Projects(sovra_core::projects::ProjectCommand::Recording(_))
    )));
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

/// `/note` alone, then a project, then the words: they are the note's, and do
/// not stick to the command.
#[gpui_kit::test]
fn words_typed_after_choosing_a_project_belong_to_the_note(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let (shell, window) = open(cx, viewport(1280., 820.));
    cx.update_window(window.into(), |_, window, cx| {
        project_list(&shell, cx);
        shell.update(cx, |s, cx| {
            s.run_project_shortcut(SkillAction::ProjectNote, "", window, cx);
        });
        window.render_frame(cx);
        window.click(("project-mention", 1usize), cx);
        window.render_frame(cx);
        window.input("Paint white walls", cx);
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).composer_input.read(cx).value().as_ref(),
            "@project Kitchen refit: Add note: Paint white walls",
        );
        shell.update(cx, |s, cx| s.submit_composer(window, cx));
    })
    .unwrap();
    check_prompt(&commands, "two", "Add note: Paint white walls");
}

/// A message for a project goes to its chat. Where a draft waits there, both stand in the
/// box for one more look, and the AI's words are still the AI's.
#[gpui_kit::test]
fn words_that_go_to_a_projects_chat_stay_the_ais(cx: &mut TestAppContext) {
    const THEIRS: &str = "@test Every Friday run pay-bills";
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let (shell, window) = open(cx, viewport(1280., 820.));
    cx.update_window(window.into(), |_, window, cx| {
        project_list(&shell, cx);
        shell.update(cx, |shell, cx| {
            assert!(shell.start_project_chat("one", window, cx));
        });
        draft(&shell, "Dear Sam", window, cx);
        shell.update(cx, |shell, cx| shell.open_regular_chat(window, cx));
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        draft(&shell, THEIRS, window, cx);
        shell.update(cx, |shell, cx| {
            shell.put_not_typed(vec![THEIRS.into()]);
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, _, cx| {
        let shell = shell.read(cx);
        assert_eq!(
            shell.draft_in_the_box(cx),
            "Dear Sam\nEvery Friday run pay-bills"
        );
        assert!(!shell.the_box_is_typed(cx));
    })
    .unwrap();
}
