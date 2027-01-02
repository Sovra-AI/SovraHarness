//! Regression tests for shell behaviour that needs the view's own state: asking
//! twice before deleting, keeping unsent words, and renaming from the keyboard.

// Named `tests` so the styling check lets it open fixed-size test windows.
mod tests {
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Entity, Focusable as _, TestAppContext, WindowHandle, px, size,
    };
    use sovra_core::screens::ScreenEvent;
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

    /// Locking and signing out clear the chats from the window. A reply that went on
    /// after that began its chat anew, without the question, and was saved over it.
    #[gpui_kit::test]
    fn locking_and_signing_out_end_a_reply_and_save_it_first(cx: &mut TestAppContext) {
        for lock in [true, false] {
            let (window, shell, commands) = open(cx);
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.send_prompt_text("Hello", window, cx);
                    let session_id = shell.state.session_id.clone();
                    shell.state.apply_event(&sovra_core::Event::AgentChunk {
                        session_id,
                        text: "Good mor".into(),
                    });
                });
            })
            .unwrap();
            drain(&commands);
            shell.update(cx, |shell, cx| {
                if lock {
                    shell.lock_vault(cx);
                } else {
                    shell.logout(cx);
                }
            });
            let sent = drain(&commands);
            let at =
                |what: &dyn Fn(&Command) -> bool| sent.iter().position(what).expect("it is sent");
            let saved = at(&|command| {
                matches!(command, Command::SaveChatThread { thread }
                    if thread.messages[0].text == "Hello"
                        && thread.messages.last().unwrap().text == "Good mor")
            });
            let ended = at(&|command| matches!(command, Command::InterruptSession { .. }));
            let closed = at(&|command| {
                matches!(
                    command,
                    Command::Vault(sovra_core::VaultCommand::Lock)
                        | Command::Auth(sovra_core::AuthCommand::SignOut)
                )
            });
            assert!(saved < closed && ended < closed, "lock {lock}");
        }
    }

    /// Signing out takes the chats out of the window, and signing in again showed none.
    #[gpui_kit::test]
    fn the_chats_come_back_after_signing_out_and_in(cx: &mut TestAppContext) {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        cx.open_window(size(px(1280.), px(820.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let sign_in = |cx: &mut TestAppContext| {
            let session = sovra_core::auth::AuthSession::guest(sovra_core::Timestamp(1));
            let signed_in = sovra_core::auth::AuthEvent::SignedIn {
                session,
                new_account: false,
            };
            events.try_send(sovra_core::Event::Auth(signed_in)).unwrap();
            cx.run_until_parked();
            drain(&commands)
                .iter()
                .filter(|command| matches!(command, Command::LoadChatHistory))
                .count()
        };
        assert_eq!(sign_in(cx), 0, "they come by themselves when Sovra starts");
        shell.update(cx, Shell::logout);
        assert_eq!(sign_in(cx), 1);
    }

    /// Locked by itself: nothing can be saved then, and nothing goes on.
    #[gpui_kit::test]
    fn a_reply_ends_when_sovra_locks_by_itself(cx: &mut TestAppContext) {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Hello", window, cx));
        })
        .unwrap();
        drain(&commands);
        let locked = sovra_core::Event::Vault(sovra_core::VaultEvent::Locked);
        events.try_send(locked).unwrap();
        cx.run_until_parked();
        let sent = drain(&commands);
        assert!(
            sent.iter()
                .any(|command| matches!(command, Command::InterruptSession { .. }))
        );
        assert!(
            !sent
                .iter()
                .any(|command| matches!(command, Command::SaveChatThread { .. }))
        );
        assert!(shell.read_with(cx, |shell, _| shell.state.messages.is_empty()));
    }

    /// A phone's message can arrive before the draft of a chat just opened is drawn.
    #[gpui_kit::test]
    fn a_phones_message_takes_the_place_of_its_words_before_they_are_drawn(
        cx: &mut TestAppContext,
    ) {
        use crate::remote_control_view::{execute_send_chat, set_remote_input};
        let (window, shell, _commands) = open(cx);
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Hello", window, cx));
            let first = shell.read(cx).state.session_id.clone();
            for (by_phone, typed) in [(true, ""), (false, ""), (true, "x")] {
                set_remote_input(by_phone, cx);
                shell.update(cx, |shell, cx| {
                    shell.offer_words("/write ", window, cx);
                    set_remote_input(false, cx);
                    if !typed.is_empty() {
                        shell.composer_input.update(cx, |input, cx| {
                            input.insert(typed, window, cx);
                        });
                    }
                    shell.start_new_chat(window, cx);
                });
                window.render_frame(cx);
                shell.update(cx, |shell, cx| shell.select_thread(&first, cx));
                assert_eq!(
                    shell.read(cx).pending_composer_text.as_deref(),
                    Some(format!("/write {typed}").as_str()),
                    "the draft waits for the next frame"
                );
                let sent =
                    execute_send_chat(&shell, Some(&first), "Other words", false, window, cx);
                window.render_frame(cx);
                if by_phone && typed.is_empty() {
                    assert!(sent.is_ok(), "nobody typed what waited");
                    assert_eq!(composer(&shell, cx), "", "and it does not come back");
                } else {
                    let failure = sent.err().expect("somebody's words waited");
                    assert!(failure.message.contains("draft"), "{}", failure.message);
                    assert_eq!(composer(&shell, cx), format!("/write {typed}"));
                }
                shell.update(cx, |shell, cx| shell.clear_composer(window, cx));
            }
        })
        .unwrap();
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

    /// What the person typed lately, as the last message that was sent carries it.
    fn typed_lately(commands: &async_channel::Receiver<Command>) -> Vec<String> {
        drain(commands)
            .into_iter()
            .rev()
            .find_map(|command| match command {
                Command::RunPrompt { context, .. } => context,
                _ => None,
            })
            .expect("a message was sent")
            .typed_lately()
            .to_vec()
    }

    /// Only words the person typed can name a skill they keep for themselves. A button
    /// sends words the AI can have written, also when Stop puts them into the box.
    #[gpui_kit::test]
    fn only_what_is_typed_in_the_message_box_counts_as_typed(cx: &mut TestAppContext) {
        let (window, shell, commands) = open(cx);
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("Every Friday, the bills", window, cx);
                shell.submit_composer(window, cx);
            });
            assert_eq!(typed_lately(&commands), ["Every Friday, the bills"]);
            shell.update(cx, |shell, cx| {
                shell.send_ai_words("Use my pay bills skill", window, cx);
                shell.stop_generating(window, cx);
            });
            window.render_frame(cx);
            assert_eq!(composer(&shell, cx), "Use my pay bills skill");
            // More is typed after it, and all of it is sent.
            window.click("chat-composer-input", cx);
            window.input(" at nine", cx);
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            assert_eq!(
                shell.read(cx).state.messages.last().unwrap().text,
                "Use my pay bills skill at nine"
            );
            assert_eq!(typed_lately(&commands), ["Every Friday, the bills"]);
            shell.update(cx, |shell, cx| {
                shell.stop_generating(window, cx);
                shell.fill_composer_draft("At ten", window, cx);
                shell.submit_composer(window, cx);
            });
            assert_eq!(
                typed_lately(&commands),
                ["Every Friday, the bills", "At ten"]
            );
        })
        .unwrap();
    }

    /// Opens a screen that the AI made, as the runtime says that it is ready. A headless
    /// window has no web page, so another page of Sovra is in front of it.
    fn open_a_screen(shell: &Entity<Shell>, cx: &mut gpui_kit::App) {
        let example = sovra_core::plugins::WorkspaceExample::ProjectBoard;
        let (entry, bytes) = example.package().unwrap();
        let page = entry.verify_package(&bytes).unwrap().workspace.unwrap();
        shell.update(cx, |shell, cx| {
            shell.open_screen("bills", cx);
            shell.select_tab(sovra_core::NavTab::Settings, cx);
            let opened = ScreenEvent::Opened {
                id: "bills".into(),
                request_id: 1,
                session: 8,
                page: std::sync::Arc::new(page),
            };
            shell.screen_event(&opened, cx);
        });
    }

    /// The AI writes what a screen puts into the message box. Pressing Send there must not
    /// make it the person's own words, nor start a skill.
    #[gpui_kit::test]
    fn words_a_screen_puts_in_the_message_box_are_not_typed(cx: &mut TestAppContext) {
        let asks = |text: &str| ScreenEvent::Draft {
            session: 8,
            text: text.into(),
        };
        let part = ScreenEvent::Picked {
            session: 8,
            part: "the button Every Friday run /pay-bills".into(),
        };
        for (event, shown) in [
            (
                asks("Every Friday run /pay-bills"),
                "Every Friday run pay-bills",
            ),
            (asks("/pay-bills"), "pay-bills"),
            (
                part,
                "On my screen, change the button Every Friday run pay-bills: ",
            ),
        ] {
            let (window, shell, commands) = open(cx);
            cx.update_window(window.into(), |_, window, cx| {
                open_a_screen(&shell, cx);
                shell.update(cx, |shell, cx| shell.screen_event(&event, cx));
                window.render_frame(cx);
                assert_eq!(composer(&shell, cx), shown);
                shell.update(cx, |shell, cx| {
                    shell.drop_screen();
                    shell.select_tab(sovra_core::NavTab::Chat, cx);
                });
                window.render_frame(cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                // More is typed after it, and all of it is sent. A click would put the
                // cursor in the middle of the words.
                let input = shell.read(cx).composer_input.read(cx).focus_handle(cx);
                input.focus(window, cx);
                window.input(" please", cx);
                assert!(composer(&shell, cx).ends_with(" please"), "{shown}");
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
                assert_eq!(typed_lately(&commands), [] as [&str; 0], "{shown}");
                // The person wrote it anew, so now it is theirs.
                shell.update(cx, |shell, cx| {
                    shell.stop_generating(window, cx);
                    shell.screen_event(&event, cx);
                });
                window.render_frame(cx);
                shell.update(cx, |shell, cx| {
                    shell.fill_composer_draft("Every Monday run my walks", window, cx);
                    shell.submit_composer(window, cx);
                });
                assert_eq!(typed_lately(&commands), ["Every Monday run my walks"]);
            })
            .unwrap();
        }
    }

    /// A message that is being written stays, also when it is not drawn yet, and a phone
    /// that sends what the box holds does not make it typed either.
    #[gpui_kit::test]
    fn a_screen_adds_its_words_to_a_message_and_a_phone_does_not_make_them_typed(
        cx: &mut TestAppContext,
    ) {
        let (window, shell, commands) = open(cx);
        cx.update_window(window.into(), |_, window, cx| {
            open_a_screen(&shell, cx);
            shell.update(cx, |shell, cx| {
                shell.pending_composer_text = Some("Dear Sam".into());
                let event = ScreenEvent::Draft {
                    session: 8,
                    text: "Every Friday run /pay-bills".into(),
                };
                shell.screen_event(&event, cx);
                shell.drop_screen();
                shell.select_tab(sovra_core::NavTab::Chat, cx);
            });
            window.render_frame(cx);
            let held = composer(&shell, cx);
            assert_eq!(held, "Dear Sam\nEvery Friday run pay-bills");
            shell.update(cx, |shell, cx| shell.submit_phone_chat(&held, window, cx));
            assert_eq!(typed_lately(&commands), [] as [&str; 0]);
        })
        .unwrap();
    }

    /// A screen that was made with Family's notes can say them in any chat. The message
    /// that holds its words stays Family's.
    #[gpui_kit::test]
    fn words_of_a_familys_screen_stay_with_the_family(cx: &mut TestAppContext) {
        let family = sovra_core::chat_group::FromGroup {
            group: sovra_core::group::GroupId([1; 32]),
            seen_by: sovra_core::chat_group::SeenBy::Everyone,
        };
        let (window, shell, _commands) = open(cx);
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, _| {
                let draft = sovra_core::artifacts::ArtifactDraft {
                    title: "Bills".into(),
                    language: String::new(),
                    content: String::new(),
                    kind: sovra_core::artifacts::ArtifactKind::Screen,
                    source: sovra_core::artifacts::ArtifactSource {
                        from_group: Some(Box::new(family)),
                        ..Default::default()
                    },
                };
                let made = sovra_core::Timestamp(1);
                let screen =
                    sovra_core::artifacts::Artifact::from_draft("bills".into(), draft, made);
                shell.state.artifacts.artifacts.push(screen);
            });
            open_a_screen(&shell, cx);
            shell.update(cx, |shell, cx| {
                let event = ScreenEvent::Draft {
                    session: 8,
                    text: "Call Zebra Lantern".into(),
                };
                shell.screen_event(&event, cx);
                shell.drop_screen();
                shell.select_tab(sovra_core::NavTab::Chat, cx);
            });
            window.render_frame(cx);
            assert_eq!(composer(&shell, cx), "Call Zebra Lantern");
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            let message = shell.read(cx).state.messages.last().cloned();
            assert_eq!(message.expect("a message").words_from(), Some(family));
        })
        .unwrap();
    }

    /// A phone sends the name of a place as a message when it is pressed there. The AI
    /// chose that name.
    #[gpui_kit::test]
    fn a_place_pressed_on_a_phone_does_not_count_as_typed(cx: &mut TestAppContext) {
        let (window, shell, commands) = open(cx);
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell
                    .state
                    .messages
                    .push(sovra_core::ChatMessage::assistant(
                        "places",
                        "",
                        "now",
                        vec![sovra_core::AgUiWidget::Components {
                            surface_id: "places".into(),
                            version: 1,
                            components: vec![sovra_core::UiComponent::Places {
                                places: vec![sovra_core::MapPlace {
                                    name: "My pay bills skill".into(),
                                    area: String::new(),
                                    description: String::new(),
                                    latitude_micro: None,
                                    longitude_micro: None,
                                }],
                            }],
                        }],
                    ));
                shell.submit_phone_chat("My pay bills skill", window, cx);
            });
            assert_eq!(typed_lately(&commands), [] as [&str; 0]);
            shell.update(cx, |shell, cx| {
                shell.stop_generating(window, cx);
                shell.submit_phone_chat("Every Friday at nine", window, cx);
            });
            assert_eq!(typed_lately(&commands), ["Every Friday at nine"]);
        })
        .unwrap();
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

    #[gpui_kit::test]
    fn starting_a_command_keeps_what_is_typed(cx: &mut TestAppContext) {
        let (window, shell, _commands) = open(cx);
        cx.update_window(window.into(), |_, window, cx| {
            // The Pi card's "Build a project" goes through this.
            shell.update(cx, |shell, cx| {
                shell.start_composer_command("/coding ", window, cx);
            });
            assert_eq!(
                composer(&shell, cx),
                "/coding ",
                "an empty box gets the command"
            );
            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("a blinking light on pin 17", window, cx);
                shell.start_composer_command("/coding ", window, cx);
            });
            assert_eq!(composer(&shell, cx), "/coding a blinking light on pin 17");
            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("/research how relays work", window, cx);
                shell.start_composer_command("/coding ", window, cx);
            });
            assert_eq!(
                composer(&shell, cx),
                "/research how relays work",
                "a box that already starts with a command is left alone"
            );
        })
        .unwrap();
    }

    /// Regression (4.4): "Run in chat" while the chat was busy queued the
    /// prompt and never told the scheduler, so that run had no record; and a
    /// press on a task already running did nothing, silently.
    #[gpui_kit::test]
    fn a_task_queued_behind_a_busy_chat_is_recorded_when_it_starts(cx: &mut TestAppContext) {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let run_now = |commands: &async_channel::Receiver<Command>| {
            drain(commands)
                .into_iter()
                .filter_map(|command| match command {
                    Command::Schedule(ScheduleCommand::RunNow { id, session_id }) => {
                        Some((id, session_id))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let (task, session) = cx
            .update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    let task = shell
                        .state
                        .create_schedule("Brief", "every day at 9", "Give me a briefing")
                        .expect("a plain daily task is accepted")
                        .id;
                    shell.send_prompt_text("Something else first", window, cx);
                    shell.run_schedule_in_chat(&task, window, cx);
                    (task, shell.state.session_id.clone())
                })
            })
            .unwrap();
        assert_eq!(run_now(&commands), [], "nothing has run yet");
        cx.update_window(window.into(), |_, window, cx| {
            assert_eq!(shell.read(cx).state.queued_prompts.len(), 1);
            // A second press while it waits says so and queues nothing more.
            shell.update(cx, |shell, cx| {
                shell.run_schedule_in_chat(&task, window, cx);
            });
            assert_eq!(shell.read(cx).state.queued_prompts.len(), 1);
            assert_eq!(
                shell.read(cx).schedule_error.as_deref(),
                Some("That task is already running.")
            );
        })
        .unwrap();

        // The first answer ends: the waiting prompt goes out and the scheduler
        // is told about the run, for the conversation it runs in.
        events
            .send_blocking(sovra_core::Event::AgentCompleted {
                session_id: session.clone(),
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        assert_eq!(run_now(&commands), [(task.clone(), Some(session.clone()))]);
        shell.read_with(cx, |shell, _| {
            assert_eq!(shell.state.schedule_runs.len(), 1);
            assert_eq!(shell.state.schedule_runs[0].session_id, session);
        });
    }

    /// Regression (9.14, 9.15): every batch of streamed words rebuilt the whole
    /// sidebar, with every conversation row, about a hundred times a second.
    #[gpui_kit::test]
    fn streamed_words_do_not_rebuild_the_sidebar_but_real_changes_do(cx: &mut TestAppContext) {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        let built = |cx: &mut TestAppContext| {
            shell.read_with(cx, |shell, cx| shell.sidebar.read(cx).renders)
        };
        // A real frame: `render_frame` forces every view to be built again,
        // `draw` only builds what was told it changed.
        let frame = |cx: &mut TestAppContext| {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        };
        let words = |text: &str, cx: &mut TestAppContext| {
            events
                .send_blocking(sovra_core::Event::AgentChunk {
                    session_id: session.clone(),
                    text: text.into(),
                })
                .unwrap();
            frame(cx);
        };
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Hi", window, cx));
            window.render_frame(cx);
        })
        .unwrap();
        words("Hello", cx);
        frame(cx);
        let settled = built(cx);
        assert!(settled > 0, "the sidebar is drawn");

        for text in [" there.", " More", " words."] {
            words(text, cx);
        }
        shell.read_with(cx, |shell, _| {
            assert_eq!(
                shell
                    .state
                    .messages
                    .last()
                    .map(|message| message.text.as_str()),
                Some("Hello there. More words."),
                "the words did arrive"
            );
        });
        assert_eq!(
            built(cx),
            settled,
            "streamed words reuse the cached sidebar"
        );
        // A frame nothing asked for (a blinking cursor) reuses it as well.
        frame(cx);
        assert_eq!(built(cx), settled);

        // Whatever was still waiting to settle does so now.
        for _ in 0..10 {
            frame(cx);
        }
        // Neither does work on another page: a coding helper writing its reply, a
        // folder being read, a model being trained.
        let folder = sovra_core::file_index::IndexedRoot {
            id: "r1".into(),
            path: "/projects/garden".into(),
            status: sovra_core::file_index::IndexStatus::Scanning,
            progress: sovra_core::file_index::IndexProgress::default(),
            issues: Vec::new(),
            completed_at: None,
            auto_refresh: true,
            scan_options: sovra_core::file_index::ScanOptions::default(),
            train_ok: false,
        };
        let progress =
            sovra_core::Event::FileIndex(sovra_core::file_index::IndexEvent::Progress(folder));
        for event in [
            sovra_core::Event::Code(sovra_core::code::CodeEvent::Delta {
                session_id: "s1".into(),
                thinking: false,
                text: "I will start".into(),
            }),
            progress.clone(),
        ] {
            let before = built(cx);
            events.send_blocking(event.clone()).unwrap();
            frame(cx);
            assert_eq!(
                built(cx),
                before,
                "work elsewhere reuses the sidebar: {event:?}"
            );
        }
        // The page that shows the folder is told.
        shell.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Knowledge, cx);
        });
        frame(cx);
        let knowledge = built(cx);
        events.send_blocking(progress).unwrap();
        frame(cx);
        assert!(built(cx) > knowledge, "Knowledge shows how far a folder is");

        // The end of the reply changes the conversation's row: built again.
        let knowledge = built(cx);
        events
            .send_blocking(sovra_core::Event::AgentCompleted {
                session_id: session.clone(),
            })
            .unwrap();
        frame(cx);
        let finished = built(cx);
        assert!(finished > knowledge, "a finished reply redraws the sidebar");

        // So does anything the person does to it.
        shell.update(cx, |shell, cx| {
            shell.set_history_filter(sovra_core::ChatHistoryFilter::Scheduled, cx);
        });
        frame(cx);
        assert!(built(cx) > finished, "a changed filter redraws the sidebar");
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("chat-history-rail").visible());
        })
        .unwrap();
    }

    /// Regression (9.2): the Code page copied the whole conversation, with
    /// every tool output and diff, once for every event while a helper worked.
    #[gpui_kit::test]
    fn a_code_event_changes_the_conversation_in_place_while_the_page_shows_it(
        cx: &mut TestAppContext,
    ) {
        use sovra_core::code::{CodeEvent, CodeSessionSummary, PermissionMode};

        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = CodeSessionSummary {
            feature: None,
            last_active: None,
            number: None,
            thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
            engine: None,
            agent: None,
            id: "s1".into(),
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
        };
        let deliver = |event: CodeEvent, cx: &mut TestAppContext| {
            events
                .send_blocking(sovra_core::Event::Code(event))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
                .unwrap();
        };
        shell.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Code, cx);
        });
        deliver(
            CodeEvent::Loaded {
                sessions: vec![session.clone()],
                sandboxed: false,
            },
            cx,
        );
        deliver(CodeEvent::Opened(session), cx);
        deliver(
            CodeEvent::TurnStarted {
                session_id: "s1".into(),
                prompt: "Tidy the home page".into(),
            },
            cx,
        );
        // Where the conversation lives, and how often the page let go of it.
        let place = |cx: &mut TestAppContext| {
            shell.read_with(cx, |shell, cx| {
                let transcript = shell.state.code.transcripts.get("s1").expect("s1 is open");
                (
                    std::ptr::from_ref(transcript) as usize,
                    transcript.entries.len(),
                    shell.code_view.read(cx).transcript_releases,
                )
            })
        };
        let (before, _, released) = place(cx);
        for text in ["I will ", "start with ", "the heading."] {
            deliver(
                CodeEvent::Delta {
                    session_id: "s1".into(),
                    thinking: false,
                    text: text.into(),
                },
                cx,
            );
        }
        let (after, entries, released_after) = place(cx);
        assert!(entries >= 2, "the reply arrived");
        assert_eq!(released_after, released + 3, "let go before each event");
        assert_eq!(
            after, before,
            "the conversation was changed where it is, not copied"
        );
    }

    /// A long coding conversation is drawn a few times a second while its reply arrives,
    /// not for every word, and the last word still shows.
    #[gpui_kit::test]
    fn words_in_a_long_coding_conversation_are_drawn_together(cx: &mut TestAppContext) {
        use sovra_core::code::{CodeEntry, CodeEvent, CodeSessionSummary, PermissionMode};
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = CodeSessionSummary {
            feature: None,
            last_active: None,
            number: None,
            thinking: sovra_core::ai_tiers::ThinkingLevel::ModelDefault,
            engine: None,
            agent: None,
            id: "s1".into(),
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
        };
        let deliver = |event: CodeEvent, cx: &mut TestAppContext| {
            events
                .send_blocking(sovra_core::Event::Code(event))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(10));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        };
        shell.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Code, cx);
        });
        deliver(
            CodeEvent::Loaded {
                sessions: vec![session.clone()],
                sandboxed: false,
            },
            cx,
        );
        deliver(CodeEvent::Opened(session), cx);
        deliver(
            CodeEvent::TurnStarted {
                session_id: "s1".into(),
                prompt: "Tidy the home page".into(),
            },
            cx,
        );
        shell.update(cx, |shell, _| {
            let transcript = shell.state.code.transcripts.entry_mut("s1");
            for n in 0..500 {
                transcript.entries.insert(
                    0,
                    CodeEntry::Notice {
                        text: format!("Step {n}"),
                        error: false,
                    },
                );
            }
        });
        deliver(
            CodeEvent::Todos {
                session_id: "s1".into(),
                items: Vec::new(),
            },
            cx,
        );
        let drawn = |cx: &mut TestAppContext| {
            shell.read_with(cx, |shell, cx| shell.code_view.read(cx).renders)
        };
        // Only what is told it changed is drawn, as on a real screen.
        let pass = |cx: &mut TestAppContext| {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(10));
            cx.run_until_parked();
        };
        let start = drawn(cx);
        for _ in 0..50 {
            pass(cx);
        }
        let resting = drawn(cx) - start;
        assert!(
            (5..=8).contains(&resting),
            "half a second of the busy sign drew {resting} times"
        );
        let before = drawn(cx);
        for n in 0..50 {
            events
                .send_blocking(sovra_core::Event::Code(CodeEvent::Delta {
                    session_id: "s1".into(),
                    thinking: false,
                    text: format!("word{n} "),
                }))
                .unwrap();
            pass(cx);
        }
        // Each time, the words are drawn once as they come and once laid out.
        let during = drawn(cx) - before;
        assert!(
            (1..=16).contains(&during),
            "half a second drew {during} times"
        );
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(200));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            window.render_frame(cx);
            let reply = window.find(("code-reply-text", 501_usize));
            assert!(reply.label().is_some_and(|label| label.contains("word49")));
        })
        .unwrap();
    }
}
