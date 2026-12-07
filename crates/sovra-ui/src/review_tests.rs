//! Regression tests for shell behaviour that needs the view's own state: asking
//! twice before deleting, keeping unsent words, and renaming from the keyboard.

// Named `tests` so the styling check lets it open fixed-size test windows.
mod tests {
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle, px, size};
    use sovra_core::{Command, ScheduleCommand};
    use sovra_runtime::Client;

    use crate::shell::Shell;

    type Fixture = (
        WindowHandle<Root>,
        Entity<Shell>,
        async_channel::Receiver<Command>,
    );

    fn open(cx: &mut TestAppContext) -> Fixture {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        (window, shell.unwrap(), commands)
    }

    fn drain(commands: &async_channel::Receiver<Command>) -> Vec<Command> {
        std::iter::from_fn(|| commands.try_recv().ok()).collect()
    }

    fn composer(shell: &Entity<Shell>, cx: &gpui_kit::App) -> String {
        shell.read(cx).composer_input.read(cx).value().to_string()
    }

    #[gpui_kit::test]
    fn stop_gives_back_the_messages_that_were_waiting(cx: &mut TestAppContext) {
        let (window, shell, commands) = open(cx);
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.send_prompt_text("Hello", window, cx);
                shell.send_prompt_text("First follow-up", window, cx);
                shell.send_prompt_text("Second follow-up", window, cx);
            });
            assert_eq!(shell.read(cx).state.queued_prompts.len(), 2);
            shell.update(cx, |shell, cx| shell.stop_generating(window, cx));
            window.render_frame(cx);
            assert!(!shell.read(cx).state.is_generating);
            assert_eq!(shell.read(cx).state.queued_prompts.len(), 0);
            assert_eq!(
                composer(&shell, cx),
                "First follow-up\n\nSecond follow-up",
                "the waiting words go back into the message box"
            );
        })
        .unwrap();
        let sent = drain(&commands);
        assert!(
        !sent.iter().any(
            |command| matches!(command, Command::RunPrompt { prompt, .. } if prompt.contains("follow-up"))
        ),
        "Stop never sends what was waiting"
    );
        assert!(
            sent.iter()
                .any(|command| matches!(command, Command::InterruptSession { .. }))
        );
    }

    #[gpui_kit::test]
    fn unsent_words_stay_with_their_conversation(cx: &mut TestAppContext) {
        let (window, shell, _commands) = open(cx);
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Hello", window, cx));
            let first = shell.read(cx).state.session_id.clone();
            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("A long question for this chat", window, cx);
            });
            window.render_frame(cx);
            shell.update(cx, |shell, cx| shell.start_new_chat(window, cx));
            window.render_frame(cx);
            assert_ne!(shell.read(cx).state.session_id, first);
            assert_eq!(composer(&shell, cx), "", "a new chat starts empty");
            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("Words for the new chat", window, cx);
            });
            window.render_frame(cx);
            let second = shell.read(cx).state.session_id.clone();
            shell.update(cx, |shell, cx| shell.select_thread(&first, cx));
            window.render_frame(cx);
            assert_eq!(composer(&shell, cx), "A long question for this chat");
            shell.update(cx, |shell, cx| shell.select_thread(&second, cx));
            window.render_frame(cx);
            assert_eq!(composer(&shell, cx), "Words for the new chat");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn deleting_a_conversation_or_a_task_asks_twice(cx: &mut TestAppContext) {
        let (window, shell, commands) = open(cx);
        let session = cx
            .update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.send_prompt_text("Hello", window, cx));
                shell.read(cx).state.session_id.clone()
            })
            .unwrap();
        drain(&commands);
        let deleted = |commands: &async_channel::Receiver<Command>| {
            drain(commands).iter().any(|command| {
                matches!(
                    command,
                    Command::DeleteChatThread { .. }
                        | Command::Schedule(ScheduleCommand::Delete { .. })
                )
            })
        };
        let still_listed = |shell: &Entity<Shell>, cx: &mut TestAppContext| {
            shell.read_with(cx, |shell, _| {
                shell
                    .state
                    .threads
                    .iter()
                    .any(|thread| thread.id == session && thread.deleted_at.is_none())
            })
        };

        // One click only arms the button.
        shell.update(cx, |shell, cx| shell.request_delete_thread(&session, cx));
        assert!(!deleted(&commands));
        assert!(still_listed(&shell, cx));
        cx.update(|cx| {
            assert!(crate::shell::PendingDelete::is(
                cx,
                &crate::shell::PendingDelete::thread(&session)
            ));
        });

        // Left alone, the first click expires.
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(6));
        cx.run_until_parked();
        shell.update(cx, |shell, cx| shell.request_delete_thread(&session, cx));
        assert!(!deleted(&commands), "an expired first click does not count");

        // A click on a different delete button does not confirm this one.
        shell.update(cx, |shell, cx| shell.request_delete_schedule("sched-1", cx));
        assert!(!deleted(&commands));
        shell.update(cx, |shell, cx| shell.request_delete_thread(&session, cx));
        assert!(!deleted(&commands));
        assert!(still_listed(&shell, cx));

        // The second click on the same button deletes.
        shell.update(cx, |shell, cx| shell.request_delete_thread(&session, cx));
        assert!(drain(&commands).iter().any(
        |command| matches!(command, Command::DeleteChatThread { session_id } if *session_id == session)
    ));
        assert!(!still_listed(&shell, cx));

        shell.update(cx, |shell, cx| shell.request_delete_schedule("sched-1", cx));
        assert!(!deleted(&commands));
        shell.update(cx, |shell, cx| shell.request_delete_schedule("sched-1", cx));
        assert!(drain(&commands).iter().any(|command| matches!(
            command,
            Command::Schedule(ScheduleCommand::Delete { id }) if id == "sched-1"
        )));
    }

    #[gpui_kit::test]
    fn renaming_a_conversation_takes_focus_and_saves_on_enter(cx: &mut TestAppContext) {
        let (window, shell, commands) = open(cx);
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Hello", window, cx));
            window.render_frame(cx);
            let session = shell.read(cx).state.session_id.clone();
            shell.update(cx, |shell, cx| {
                shell.begin_rename_thread(&session, window, cx);
            });
            window.render_frame(cx);
            assert!(shell.read(cx).state.renaming_thread_id.is_some());
            // Typing goes straight into the field: no click was needed.
            window.input(" renamed", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(shell.read_with(cx, |shell, _| shell.state.renaming_thread_id.is_none()));
        assert!(drain(&commands).iter().any(|command| matches!(
            command,
            Command::SaveChatThread { thread } if thread.title.contains("renamed")
        )));
    }

    #[gpui_kit::test]
    fn escape_backs_out_of_a_rename(cx: &mut TestAppContext) {
        let (window, shell, commands) = open(cx);
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Hello", window, cx));
            window.render_frame(cx);
            let session = shell.read(cx).state.session_id.clone();
            shell.update(cx, |shell, cx| {
                shell.begin_rename_thread(&session, window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
        drain(&commands);
        cx.update_window(window.into(), |_, window, cx| {
            window.input(" unwanted", cx);
            window.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(shell.read_with(cx, |shell, _| shell.state.renaming_thread_id.is_none()));
        assert!(!drain(&commands).iter().any(|command| matches!(
            command,
            Command::SaveChatThread { thread } if thread.title.contains("unwanted")
        )));
    }
}
