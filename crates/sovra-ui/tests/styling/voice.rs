//! Voice is reachable at every supported size and keeps work in its originating draft.
use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{App, AppContext as _, ScrollDelta, TestAppContext, Window, point, px, size};
use sovra_core::{
    ChatMessage, ChatThread, Command, Event, NavTab, Timestamp,
    ai_tiers::ThinkingLevel,
    code::{CodeEntry, CodeEvent, CodeSessionSummary, CodeTranscript, PermissionMode},
    voice::{VoiceActivity, VoiceCommand, VoiceEvent, VoiceState},
};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

fn settle(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

fn reveal_chat_control(window: &mut Window, id: (&'static str, usize), cx: &mut App) {
    for _ in 0..120 {
        window.render_frame(cx);
        let play = window.find(id);
        let pane = window.find("chat-scroll-area").bounds();
        let bounds = play.bounds();
        if play.visible() && bounds.top() >= pane.top() && bounds.bottom() <= pane.bottom() {
            return;
        }
        window.scroll(
            "chat-scroll-area",
            ScrollDelta::Pixels(point(px(0.), pane.center().y - bounds.center().y)),
            cx,
        );
    }
    panic!("could not bring {id:?} into view");
}

fn playback_copy_removed(window: &Window) -> bool {
    const REMOVED: [&str; 3] = [
        "Preparing audio…",
        "Preparing the next part to read…",
        "Reading aloud…",
    ];
    window.elements().iter().any(|element| {
        REMOVED.iter().any(|text| {
            element.label().is_some_and(|value| value.contains(text))
                || element.value().is_some_and(|value| value.contains(text))
                || element
                    .description()
                    .is_some_and(|value| value.contains(text))
        })
    })
}

fn same_icon_size(
    play: gpui_kit::Bounds<gpui_kit::Pixels>,
    copy: gpui_kit::Bounds<gpui_kit::Pixels>,
) -> bool {
    f32::from(play.size.width - copy.size.width).abs() < 1.
        && f32::from(play.size.height - copy.size.height).abs() < 1.
}

fn reveal_code_control(window: &mut Window, id: (&'static str, usize), cx: &mut App) {
    for turn in 0..80 {
        window.render_frame(cx);
        let pane = window.find("code-workspace-scroll").bounds();
        let Some(play) = window.try_find(id) else {
            // Too far out of sight to be drawn: look for it upwards, then downwards.
            let pane_up = if turn < 40 { 1. } else { -1. };
            window.scroll(
                "code-workspace-scroll",
                ScrollDelta::Pixels(point(px(0.), pane.size.height * pane_up)),
                cx,
            );
            continue;
        };
        let bounds = play.bounds();
        if play.visible() && bounds.top() >= pane.top() && bounds.bottom() <= pane.bottom() {
            return;
        }
        window.scroll(
            "code-workspace-scroll",
            ScrollDelta::Pixels(point(px(0.), pane.center().y - bounds.center().y)),
            cx,
        );
    }
    panic!("could not bring {id:?} into view");
}

fn inside_window(bounds: gpui_kit::Bounds<gpui_kit::Pixels>, width: f32, height: f32) -> bool {
    bounds.left() >= px(0.)
        && bounds.top() >= px(0.)
        && bounds.right() <= px(width)
        && bounds.bottom() <= px(height)
}

#[gpui_kit::test]
fn every_message_has_a_visible_play_icon_that_reads_its_own_words(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for message in [
                ChatMessage::user("question", "When is dinner?", "Earlier"),
                ChatMessage::assistant(
                    "answer",
                    "Dinner is at seven. ".repeat(50),
                    "Earlier",
                    vec![],
                ),
            ] {
                let (client, commands, events) = Client::loopback();
                cx.update(|cx| {
                    sovra_ui::init(client, cx);
                    Theme::change(mode, None, cx);
                    design::set_interface_scale(
                        sovra_core::models::InterfaceScale::from_percent(scale),
                        cx,
                    );
                });
                let mut entity = None;
                let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                    let shell = cx.new(|cx| Shell::new(0, window, cx));
                    entity = Some(shell.clone());
                    Root::new(shell, window, cx)
                });
                let shell = entity.unwrap();
                let mut thread = ChatThread::new("voice-icons", Timestamp(1));
                thread.messages.push(message.clone());
                events
                    .send_blocking(Event::ChatHistoryLoaded {
                        threads: vec![thread],
                    })
                    .unwrap();
                events
                    .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
                        supported: true,
                        installed: true,
                        ..VoiceState::default()
                    })))
                    .unwrap();
                settle(cx);
                cx.update_window(window.into(), |_, window, cx| {
                    shell.update(cx, |shell, cx| shell.select_thread("voice-icons", cx));
                    window.render_frame(cx);
                    reveal_chat_control(window, ("voice-read-message", 0), cx);
                    let play = window.find(("voice-read-message", 0usize));
                    assert!(play.visible(), "play must be visible without hovering");
                    assert_eq!(play.label(), Some("Read this message aloud"));
                    let bounds = play.bounds();
                    assert!(bounds.left() >= px(0.) && bounds.right() <= px(width));
                    assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(height));
                    if message.id == "answer" {
                        let answer = window.find(("assistant-answer", 0usize));
                        let top = window.find(("voice-read-message-top", 0usize));
                        assert_eq!(top.label(), Some("Read this message aloud"));
                        assert!(
                            top.bounds().bottom() <= answer.bounds().top(),
                            "long replies must show play before their text"
                        );
                        assert!(
                            bounds.top() >= answer.bounds().bottom(),
                            "long replies must also show play after their text"
                        );
                    }
                    window.click(("voice-read-message", 0usize), cx);
                    window.render_frame(cx);
                    assert!(window.try_find("voice-panel").is_none());
                    assert!(!playback_copy_removed(window));
                })
                .unwrap();
                let observed: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
                assert!(
                    observed.iter().any(|command| {
                        *command
                            == Command::Voice(VoiceCommand::Speak {
                                message_id: message.id.clone(),
                                text: message.text.clone(),
                            })
                    }),
                    "expected playback command, observed {observed:?}"
                );
                let copy_id = if message.id == "answer" {
                    ("copy-message", 0usize)
                } else {
                    ("copy-user-message", 0usize)
                };
                events
                    .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
                        supported: true,
                        installed: true,
                        enabled: true,
                        activity: VoiceActivity::PreparingSpeech,
                        message_id: Some(message.id.clone()),
                        ..VoiceState::default()
                    })))
                    .unwrap();
                settle(cx);
                cx.update_window(window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    reveal_chat_control(window, ("voice-read-message", 0), cx);
                    assert!(window.try_find("voice-panel").is_none());
                    assert!(!playback_copy_removed(window));
                    assert_eq!(
                        window.find(("voice-pause-message", 0usize)).label(),
                        Some("Pause reading")
                    );
                    assert_eq!(
                        window.find(("voice-stop-message", 0usize)).label(),
                        Some("Stop reading")
                    );
                })
                .unwrap();
                events
                    .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
                        supported: true,
                        installed: true,
                        enabled: true,
                        activity: VoiceActivity::Speaking,
                        message_id: Some(message.id.clone()),
                        ..VoiceState::default()
                    })))
                    .unwrap();
                settle(cx);
                cx.update_window(window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    reveal_chat_control(window, ("voice-read-message", 0), cx);
                    assert!(!playback_copy_removed(window));
                    reveal_chat_control(window, ("voice-pause-message", 0), cx);
                    let pause = window.find(("voice-pause-message", 0usize));
                    let pause_bounds = pause.bounds();
                    reveal_chat_control(window, ("voice-stop-message", 0), cx);
                    let stop = window.find(("voice-stop-message", 0usize));
                    let stop_bounds = stop.bounds();
                    assert_eq!(pause.label(), Some("Pause reading"));
                    assert_eq!(stop.label(), Some("Stop reading"));
                    let copy = window.find(copy_id);
                    assert!(
                        same_icon_size(pause_bounds, copy.bounds()),
                        "pause {:?} copy {:?}",
                        pause_bounds,
                        copy.bounds()
                    );
                    assert!(
                        same_icon_size(stop_bounds, copy.bounds()),
                        "stop {:?} copy {:?}",
                        stop_bounds,
                        copy.bounds()
                    );
                    reveal_chat_control(window, ("voice-pause-message", 0), cx);
                    assert!(inside_window(
                        window.find(("voice-pause-message", 0usize)).bounds(),
                        width,
                        height
                    ));
                    reveal_chat_control(window, ("voice-stop-message", 0), cx);
                    assert!(inside_window(
                        window.find(("voice-stop-message", 0usize)).bounds(),
                        width,
                        height
                    ));
                    window.click(("voice-pause-message", 0usize), cx);
                    reveal_chat_control(window, ("voice-stop-message", 0), cx);
                    window.click(("voice-stop-message", 0usize), cx);
                })
                .unwrap();
                let transport: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
                assert!(transport.contains(&Command::Voice(VoiceCommand::Pause)));
                assert!(transport.contains(&Command::Voice(VoiceCommand::Stop)));
                events
                    .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
                        supported: true,
                        installed: true,
                        enabled: true,
                        activity: VoiceActivity::Paused,
                        message_id: Some(message.id.clone()),
                        ..VoiceState::default()
                    })))
                    .unwrap();
                settle(cx);
                cx.update_window(window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    reveal_chat_control(window, ("voice-read-message", 0), cx);
                    let resume = window.find(("voice-resume-message", 0usize));
                    let stop = window.find(("voice-stop-message", 0usize));
                    assert_eq!(resume.label(), Some("Resume reading"));
                    assert_eq!(stop.label(), Some("Stop reading"));
                    assert!(window.try_find(("voice-pause-message", 0usize)).is_none());
                    reveal_chat_control(window, ("voice-resume-message", 0), cx);
                    assert!(inside_window(
                        window.find(("voice-resume-message", 0usize)).bounds(),
                        width,
                        height
                    ));
                    window.click(("voice-resume-message", 0usize), cx);
                    window.remove_window();
                })
                .unwrap();
                assert!(
                    std::iter::from_fn(|| commands.try_recv().ok())
                        .any(|command| command == Command::Voice(VoiceCommand::Resume))
                );
            }
        }
    }
}

#[gpui_kit::test]
fn code_reply_play_survives_shell_refresh_and_reads_the_reply(cx: &mut TestAppContext) {
    let prompt = "Please explain the change.";
    let reply = "The answer is ready. ".repeat(50);
    assert!(reply.len() >= 800);
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(0, window, cx);
                    shell.select_tab(NavTab::Code, cx);
                    shell
                });
                Root::new(shell, window, cx)
            });
            let session_id = "voice-code";
            let session = CodeSessionSummary {
                feature: None,
                last_active: None,
                number: None,
                id: session_id.into(),
                title: "Voice example".into(),
                folder: "/projects/voice-example".into(),
                mode: PermissionMode::Manual,
                model: None,
                draft: String::new(),
                archived: false,
                device: None,
                language: None,
                worktree_root: None,
                project: None,
                thinking: ThinkingLevel::default(),
                engine: None,
                agent: None,
                surface: sovra_core::code::Surface::Transcript,
            };
            for event in [
                CodeEvent::Loaded {
                    sessions: vec![session.clone()],
                    sandboxed: false,
                },
                CodeEvent::Opened(session),
                CodeEvent::ConversationRestored {
                    session_id: session_id.into(),
                    transcript: CodeTranscript {
                        entries: vec![
                            CodeEntry::Prompt(prompt.into()),
                            CodeEntry::Reply {
                                text: reply.clone(),
                                thinking: String::new(),
                            },
                        ],
                        ..CodeTranscript::default()
                    },
                },
            ] {
                events.send_blocking(Event::Code(event)).unwrap();
            }
            events
                .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
                    supported: true,
                    installed: true,
                    ..VoiceState::default()
                })))
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                reveal_code_control(window, ("code-play-message", 0), cx);
                assert_eq!(
                    window.find(("code-play-message", 0usize)).label(),
                    Some("Read this message aloud")
                );
                window.click(("code-play-message", 0usize), cx);
                reveal_code_control(window, ("code-play-message", 1), cx);
                let answer = window.find(("code-reply-text", 1usize));
                let before = window.find(("code-play-message", 1usize));
                let after = window.find(("code-play-message-end", 1usize));
                assert_eq!(before.label(), Some("Read this message aloud"));
                assert_eq!(after.label(), Some("Read this message aloud"));
                assert!(before.bounds().bottom() <= answer.bounds().top());
                assert!(after.bounds().top() >= answer.bounds().bottom());
                window.click(("code-play-message", 1usize), cx);
                reveal_code_control(window, ("code-play-message-end", 1), cx);
                window.click(("code-play-message-end", 1usize), cx);
                window.render_frame(cx);
                assert!(window.try_find("voice-panel").is_none());
                assert!(!playback_copy_removed(window));
            })
            .unwrap();
            settle(cx);
            let observed: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
            assert!(observed.contains(&Command::Voice(VoiceCommand::Speak {
                message_id: "code-message-0".into(),
                text: prompt.into(),
            })));
            assert!(
                observed
                    .iter()
                    .filter(|command| {
                        **command
                            == Command::Voice(VoiceCommand::Speak {
                                message_id: "code-message-1".into(),
                                text: reply.clone(),
                            })
                    })
                    .count()
                    >= 2
            );
            events
                .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
                    supported: true,
                    installed: true,
                    enabled: true,
                    activity: VoiceActivity::Speaking,
                    message_id: Some("code-message-1".into()),
                    ..VoiceState::default()
                })))
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                reveal_code_control(window, ("code-pause-message", 1), cx);
                let pause = window.find(("code-pause-message", 1usize));
                let stop = window.find(("code-stop-message", 1usize));
                let play = window.find(("code-play-message", 1usize));
                assert_eq!(pause.label(), Some("Pause reading"));
                assert_eq!(stop.label(), Some("Stop reading"));
                assert!(same_icon_size(pause.bounds(), play.bounds()));
                assert!(same_icon_size(stop.bounds(), play.bounds()));
                assert!(inside_window(pause.bounds(), width, height));
                assert!(inside_window(stop.bounds(), width, height));
                assert!(window.try_find("voice-panel").is_none());
                window.click(("code-pause-message", 1usize), cx);
                window.click(("code-stop-message", 1usize), cx);
            })
            .unwrap();
            settle(cx);
            let transport: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
            assert!(transport.contains(&Command::Voice(VoiceCommand::Pause)));
            assert!(transport.contains(&Command::Voice(VoiceCommand::Stop)));
            events
                .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
                    supported: true,
                    installed: true,
                    enabled: true,
                    activity: VoiceActivity::Paused,
                    message_id: Some("code-message-1".into()),
                    ..VoiceState::default()
                })))
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                reveal_code_control(window, ("code-resume-message", 1), cx);
                assert_eq!(
                    window.find(("code-resume-message", 1usize)).label(),
                    Some("Resume reading")
                );
                assert!(inside_window(
                    window.find(("code-resume-message", 1usize)).bounds(),
                    width,
                    height
                ));
                window.click(("code-resume-message", 1usize), cx);
            })
            .unwrap();
            // Resume is deferred until this Code view releases the click.
            // Closing the window in the same turn drops that callback.
            settle(cx);
            assert!(
                std::iter::from_fn(|| commands.try_recv().ok())
                    .any(|command| command == Command::Voice(VoiceCommand::Resume))
            );
            cx.update_window(window.into(), |_, window, _| window.remove_window())
                .unwrap();
        }
    }
}

#[gpui_kit::test]
fn earlier_code_replies_keep_their_play_button_while_a_new_reply_streams(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Code, cx);
            shell
        });
        Root::new(shell, window, cx)
    });
    let session_id = "voice-code-stream";
    let session = CodeSessionSummary {
        feature: None,
        last_active: None,
        number: None,
        id: session_id.into(),
        title: "Voice example".into(),
        folder: "/projects/voice-example".into(),
        mode: PermissionMode::Manual,
        model: None,
        draft: String::new(),
        archived: false,
        device: None,
        language: None,
        worktree_root: None,
        project: None,
        thinking: ThinkingLevel::default(),
        engine: None,
        agent: None,
        surface: sovra_core::code::Surface::Transcript,
    };
    for event in [
        CodeEvent::Loaded {
            sessions: vec![session.clone()],
            sandboxed: false,
        },
        CodeEvent::Opened(session),
        CodeEvent::ConversationRestored {
            session_id: session_id.into(),
            transcript: CodeTranscript {
                entries: vec![
                    CodeEntry::Reply {
                        text: "The first answer is ready.".into(),
                        thinking: String::new(),
                    },
                    CodeEntry::Prompt("One more change".into()),
                    CodeEntry::Reply {
                        text: "I am writing the next answer".into(),
                        thinking: String::new(),
                    },
                ],
                running: true,
                ..CodeTranscript::default()
            },
        },
    ] {
        events.send_blocking(Event::Code(event)).unwrap();
    }
    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
            supported: true,
            installed: true,
            ..VoiceState::default()
        })))
        .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(("code-play-message", 0usize)).visible());
        assert!(window.try_find(("code-play-message", 2usize)).is_none());
        window.click(("code-play-message", 0usize), cx);
    })
    .unwrap();
    settle(cx);
    let observed: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(observed.contains(&Command::Voice(VoiceCommand::Speak {
        message_id: "code-message-0".into(),
        text: "The first answer is ready.".into(),
    })));
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn voice_setup_preserves_draft_and_fits_small_wide_and_large_text(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let mut view = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                view = Some(shell.clone());
                shell.update(cx, |shell, cx| {
                    shell.select_tab(NavTab::Chat, cx);
                    shell.fill_composer_draft("My shopping list:", window, cx);
                });
                Root::new(shell, window, cx)
            });
            events
                .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
                    supported: true,
                    ..VoiceState::default()
                })))
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click("voice-microphone", cx);
                window.render_frame(cx);
                assert_eq!(
                    window.find_by_label("Message Sovra").value(),
                    Some("My shopping list:")
                );
                reveal_voice(window, "voice-install", cx);
                let button = window.find("voice-install");
                assert!(
                    button.visible(),
                    "setup action must be visible at {width}x{height} scale {scale}"
                );
                let bounds = button.bounds();
                assert!(
                    bounds.left() >= px(0.)
                        && bounds.top() >= px(0.)
                        && bounds.right() <= px(width)
                        && bounds.bottom() <= px(height),
                    "setup action must fit: {bounds:?}"
                );
                assert!(window.find("composer-send-btn").visible());
                window.click("voice-install", cx);
            })
            .unwrap();
            assert!(
                std::iter::from_fn(|| commands.try_recv().ok())
                    .any(|c| c == Command::Voice(VoiceCommand::Install))
            );
            for (stage, expected) in [
                (
                    sovra_core::voice::VoiceSetupStage::Checking,
                    "Checking download",
                ),
                (
                    sovra_core::voice::VoiceSetupStage::Installing {
                        completed: 1,
                        total: 3,
                    },
                    "Installing Voice",
                ),
            ] {
                events
                    .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
                        supported: true,
                        download: Some((361_000_000, 361_000_000)),
                        setup_stage: stage,
                        ..VoiceState::default()
                    })))
                    .unwrap();
                settle(cx);
                cx.update_window(window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    let status = window.find("voice-status");
                    let text = status.label().unwrap();
                    assert!(text.starts_with(expected), "{text}");
                    assert!(!text.contains("361 / 361"));
                })
                .unwrap();
            }
            events
                .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
                    supported: true,
                    installed: true,
                    ..VoiceState::default()
                })))
                .unwrap();
            settle(cx);
            assert!(
                !std::iter::from_fn(|| commands.try_recv().ok())
                    .any(|c| matches!(c, Command::Voice(VoiceCommand::Record { .. })))
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                reveal_voice(window, "voice-dismiss", cx);
                window.click("voice-dismiss", cx);
                window.render_frame(cx);
                assert_eq!(
                    window.find_by_label("Message Sovra").value(),
                    Some("My shopping list:")
                );
                window.remove_window();
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn late_transcript_extends_the_original_chat_and_messages_can_be_read(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut entity = None;
    let window = cx.open_window(size(px(1100.), px(800.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = entity.unwrap();
    let mut original = ChatThread::new("original", Timestamp(1));
    original.messages.push(ChatMessage::assistant(
        "reply",
        "Dinner is at seven.",
        "Earlier",
        vec![],
    ));
    events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![original, ChatThread::new("other", Timestamp(2))],
        })
        .unwrap();
    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
            supported: true,
            installed: true,
            ..VoiceState::default()
        })))
        .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_thread("original", cx));
        window.render_frame(cx);
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("My list:", window, cx);
        });
        window.render_frame(cx);
        window.click("voice-microphone", cx);
        window.click("voice-microphone", cx);
    })
    .unwrap();
    let submitted: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert_eq!(
        submitted
            .iter()
            .filter(|command| matches!(command, Command::Voice(VoiceCommand::Record { .. })))
            .count(),
        1
    );
    let (session_id, request_id) = submitted
        .into_iter()
        .find_map(|c| {
            if let Command::Voice(VoiceCommand::Record {
                session_id,
                request_id,
            }) = c
            {
                Some((session_id, request_id))
            } else {
                None
            }
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_thread("other", cx));
        window.render_frame(cx);
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("Other draft", window, cx);
        });
    })
    .unwrap();
    events
        .send_blocking(Event::Voice(VoiceEvent::Transcript {
            session_id,
            request_id,
            text: "Buy milk.".into(),
        }))
        .unwrap();
    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
            supported: true,
            installed: true,
            recording_request: Some(("original".into(), request_id)),
            detected_languages: vec!["en".into()],
            ..VoiceState::default()
        })))
        .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find_by_label("Message Sovra").value(),
            Some("Other draft")
        );
        assert!(window.try_find("voice-detected-language").is_none());
        shell.update(cx, |shell, cx| shell.select_thread("original", cx));
        window.render_frame(cx);
        assert_eq!(
            window.find("voice-detected-language").label(),
            Some("Detected language · English")
        );
        assert_eq!(
            window.find_by_label("Message Sovra").value(),
            Some("My list: Buy milk.")
        );
        window.click(("voice-read-message", 0usize), cx);
    })
    .unwrap();
    assert!(std::iter::from_fn(||commands.try_recv().ok()).any(|c|matches!(c,Command::Voice(VoiceCommand::Speak{message_id,text}) if message_id=="reply"&&text=="Dinner is at seven.")));
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
}

fn reveal_voice(window: &mut Window, id: &'static str, cx: &mut App) {
    for _ in 0..30 {
        window.render_frame(cx);
        let pane = window.find("voice-panel-scroll").bounds();
        let target = window.find(id).bounds();
        assert!(
            target.left() >= pane.left() && target.right() <= pane.right(),
            "voice action must fit horizontally"
        );
        if target.top() >= pane.top() && target.bottom() <= pane.bottom() {
            return;
        }
        let delta = if target.top() < pane.top() {
            pane.top() - target.top()
        } else {
            pane.bottom() - target.bottom()
        };
        window.scroll(
            "voice-panel-scroll",
            ScrollDelta::Pixels(point(px(0.), delta)),
            cx,
        );
    }
    panic!("voice action must be reachable without hiding the draft");
}

#[gpui_kit::test]
fn microphone_shows_input_and_keeps_transcription_progress_visible(cx: &mut TestAppContext) {
    use sovra_core::voice::VoiceActivity;
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1100.), px(800.)), |window, cx| {
        Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
    });
    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
            supported: true,
            installed: true,
            ..VoiceState::default()
        })))
        .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("voice-microphone", cx);
    })
    .unwrap();
    let mut state = VoiceState {
        supported: true,
        installed: true,
        activity: VoiceActivity::Recording,
        microphone: Some("Test microphone".into()),
        input_level: 42,
        ..VoiceState::default()
    };
    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(state.clone())))
        .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("voice-input-level").label(),
            Some("Microphone input level: 42 percent")
        );
        assert!(window.try_find("voice-speed").is_none());
        window.click("voice-microphone", cx);
        window.render_frame(cx);
        assert!(window.find("voice-recording-strip").visible());
        assert!(window.try_find("voice-panel").is_none());
    })
    .unwrap();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok())
            .any(|c| c == Command::Voice(VoiceCommand::FinishRecording))
    );
    state.activity = VoiceActivity::Transcribing;
    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(state)))
        .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("voice-status")
                .label()
                .unwrap()
                .starts_with("Writing your words")
        );
        window.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn voice_skills_examples_and_shortcuts_reach_real_actions(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut entity = None;
    let window = cx.open_window(size(px(1100.), px(900.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = entity.unwrap();
    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
            supported: true,
            installed: true,
            ..VoiceState::default()
        })))
        .unwrap();
    settle(cx);
    for (name, title) in [
        ("dictate", "Speak instead of typing"),
        ("read-aloud", "Listen to a message"),
    ] {
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
            window.render_frame(cx);
            window.click("skill-search", cx);
            window.press(
                if cfg!(target_os = "macos") {
                    "cmd-a"
                } else {
                    "ctrl-a"
                },
                cx,
            );
            window.input(name, cx);
            window.render_frame(cx);
            let index = (0..160usize)
                .find(|index| {
                    window
                        .try_find(("skill-card-text", *index))
                        .is_some_and(|card| card.label().is_some_and(|label| label.contains(title)))
                })
                .unwrap();
            let action = if name == "dictate" {
                "skill-use"
            } else {
                "skill-try-example"
            };
            for _ in 0..30 {
                let pane = window.find("sovra-skills-view").bounds();
                let button = window.find((action, index)).bounds();
                if button.top() >= pane.top() && button.bottom() <= pane.bottom() {
                    break;
                }
                window.scroll(
                    "sovra-skills-view",
                    ScrollDelta::Pixels(point(px(0.), pane.bottom() - button.bottom())),
                    cx,
                );
                window.render_frame(cx);
            }
            window.click((action, index), cx);
            window.render_frame(cx);
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            if name == "dictate" {
                window.render_frame(cx);
                assert!(window.find("chat-skill-help").visible());
                window.click("help-open-action", cx);
            }
        })
        .unwrap();
        let seen: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        if name == "dictate" {
            let request = seen.iter().find_map(|command| match command {
                Command::Voice(VoiceCommand::Record {
                    session_id,
                    request_id,
                }) => Some((session_id.clone(), *request_id)),
                _ => None,
            });
            let Some(recording_request) = request else {
                panic!("dictation example must start recording");
            };
            events
                .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
                    supported: true,
                    installed: true,
                    recording_request: Some(recording_request),
                    ..VoiceState::default()
                })))
                .unwrap();
            settle(cx);
        } else {
            assert!(seen.iter().any(|command| matches!(command,Command::Voice(VoiceCommand::Speak{text,..}) if text == "Dinner will be ready at seven.")));
            events
                .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
                    supported: true,
                    installed: true,
                    activity: VoiceActivity::Speaking,
                    message_id: Some("voice-skill".into()),
                    ..VoiceState::default()
                })))
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert_eq!(
                    window.find("voice-microphone").label(),
                    Some("Open reading controls")
                );
                window.click("voice-microphone", cx);
                window.render_frame(cx);
                assert!(window.find("voice-panel").visible());
                assert_eq!(window.find("voice-pause").label(), Some("Pause"));
                assert_eq!(window.find("voice-stop").label(), Some("Stop"));
            })
            .unwrap();
            events
                .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
                    supported: true,
                    installed: true,
                    ..VoiceState::default()
                })))
                .unwrap();
            settle(cx);
        }
    }
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("/speak A direct shortcut.", window, cx);
            shell.submit_composer(window, cx);
        });
    })
    .unwrap();
    assert!(std::iter::from_fn(||commands.try_recv().ok()).any(|command|matches!(command,Command::Voice(VoiceCommand::Speak{text,..}) if text == "A direct shortcut.")));
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn read_aloud_shortcut_keeps_playback_controls_available(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut entity = None;
    let window = cx.open_window(size(px(1100.), px(900.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = entity.unwrap();
    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
            supported: true,
            installed: true,
            ..VoiceState::default()
        })))
        .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft(
                "/read-aloud A local playback check with a second sentence.",
                window,
                cx,
            );
            shell.submit_composer(window, cx);
        });
    })
    .unwrap();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
            matches!(command, Command::Voice(VoiceCommand::Speak { message_id, text })
                if message_id == "voice-skill" && text == "A local playback check with a second sentence.")
        })
    );

    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
            supported: true,
            installed: true,
            activity: VoiceActivity::Speaking,
            message_id: Some("voice-skill".into()),
            ..VoiceState::default()
        })))
        .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("voice-microphone").label(),
            Some("Open reading controls")
        );
        window.click("voice-microphone", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("voice-panel").is_some(),
            "microphone label: {:?}",
            window
                .try_find("voice-microphone")
                .and_then(|mic| mic.label().map(str::to_owned))
        );
        assert_eq!(window.find("voice-pause").label(), Some("Pause"));
        assert_eq!(window.find("voice-stop").label(), Some("Stop"));
        window.click("voice-pause", cx);
    })
    .unwrap();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok())
            .any(|command| command == Command::Voice(VoiceCommand::Pause))
    );

    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
            supported: true,
            installed: true,
            activity: VoiceActivity::Paused,
            message_id: Some("voice-skill".into()),
            ..VoiceState::default()
        })))
        .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("voice-resume").label(), Some("Resume"));
        assert_eq!(window.find("voice-stop").label(), Some("Stop"));
        window.click("voice-resume", cx);
        window.click("voice-stop", cx);
        window.remove_window();
    })
    .unwrap();
    let transport: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(transport.contains(&Command::Voice(VoiceCommand::Resume)));
    assert!(transport.contains(&Command::Voice(VoiceCommand::Stop)));
}

#[gpui_kit::test]
fn recording_wave_and_permission_recovery_fit_without_covering_the_draft(cx: &mut TestAppContext) {
    use sovra_core::voice::{MicrophoneIssue, VoiceActivity};
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                shell.update(cx, |shell, cx| {
                    shell.fill_composer_draft("Keep this draft", window, cx);
                });
                Root::new(shell, window, cx)
            });
            let mut state = VoiceState {
                supported: true,
                installed: true,
                ..VoiceState::default()
            };
            events
                .send_blocking(Event::Voice(VoiceEvent::Changed(state.clone())))
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click("voice-microphone", cx);
                window.render_frame(cx);
            })
            .unwrap();
            settle(cx);
            let (session, request) = std::iter::from_fn(|| commands.try_recv().ok())
                .find_map(|command| {
                    if let Command::Voice(VoiceCommand::Record {
                        session_id,
                        request_id,
                    }) = command
                    {
                        Some((session_id, request_id))
                    } else {
                        None
                    }
                })
                .unwrap_or_else(|| {
                    panic!("microphone must start at {width}x{height}, {scale}% in {mode:?}")
                });
            state.recording_request = Some((session, request));
            state.activity = VoiceActivity::Recording;
            let mut silent_height = px(0.);
            for level in [0, 80] {
                state.input_level = level;
                events
                    .send_blocking(Event::Voice(VoiceEvent::Changed(state.clone())))
                    .unwrap();
                settle(cx);
                cx.update_window(window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    assert!(window.try_find("voice-panel").is_none());
                    let bar = window.find(("voice-wave-bar", 8usize)).bounds();
                    if level == 0 {
                        silent_height = bar.size.height;
                    } else {
                        assert!(bar.size.height > silent_height);
                    }
                    for id in [
                        "voice-recording-strip",
                        "voice-finish",
                        "voice-stop",
                        "chat-composer-input",
                    ] {
                        let bounds = window.find(id).bounds();
                        assert!(
                            bounds.left() >= px(0.)
                                && bounds.top() >= px(0.)
                                && bounds.right() <= px(width)
                                && bounds.bottom() <= px(height),
                            "{id}: {bounds:?}"
                        );
                    }
                    assert_eq!(
                        window.find_by_label("Message Sovra").value(),
                        Some("Keep this draft")
                    );
                })
                .unwrap();
            }
            state.activity = VoiceActivity::Idle;
            state.microphone_issue = Some(MicrophoneIssue::Denied);
            state.notice = Some(MicrophoneIssue::Denied.to_string());
            events
                .send_blocking(Event::Voice(VoiceEvent::Changed(state)))
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.try_find("voice-recording-strip").is_none());
                reveal_voice(window, "voice-permission-settings", cx);
                window.click("voice-permission-settings", cx);
                assert_eq!(
                    window.find_by_label("Message Sovra").value(),
                    Some("Keep this draft")
                );
                window.remove_window();
            })
            .unwrap();
            assert!(
                std::iter::from_fn(|| commands.try_recv().ok())
                    .any(|c| c == Command::Voice(VoiceCommand::OpenMicrophoneSettings))
            );
        }
    }
}

#[gpui_kit::test]
fn say_shortcut_uses_voice_and_shows_settings_without_a_model(cx: &mut TestAppContext) {
    use sovra_core::{
        skills::{SkillAction, SkillEvent, SkillKind, builtin_skills},
        voice::ReadingVoice,
    };

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut entity = None;
    let window = cx.open_window(size(px(1100.), px(900.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = entity.unwrap();
    let mut skills = builtin_skills();
    let mut say = skills
        .iter()
        .find(|skill| skill.name == "read-aloud")
        .unwrap()
        .clone();
    say.name = "say".into();
    say.aliases.clear();
    say.kind = SkillKind::Action(SkillAction::Say);
    let settings = sovra_core::skills::Skill {
        name: "say-settings".into(),
        kind: SkillKind::Action(SkillAction::SaySettings),
        ..say.clone()
    };
    skills.extend([say, settings]);
    events
        .send_blocking(Event::Skills(SkillEvent::Loaded {
            skills,
            issues: vec![],
        }))
        .unwrap();
    let mut state = VoiceState {
        supported: true,
        ..VoiceState::default()
    };
    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(state.clone())))
        .unwrap();
    settle(cx);

    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("/say Ready when you are.", window, cx);
            shell.submit_composer(window, cx);
        });
    })
    .unwrap();
    let requested: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(requested.contains(&Command::Voice(VoiceCommand::Install)));
    assert!(
        !requested
            .iter()
            .any(|command| matches!(command, Command::Voice(VoiceCommand::Speak { .. })))
    );

    state.installed = true;
    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(state.clone())))
        .unwrap();
    settle(cx);
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
            matches!(command, Command::Voice(VoiceCommand::Speak { message_id, text })
            if message_id == "say-playback" && text == "Ready when you are.")
        })
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("voice-panel-popup").expanded(), Some(true));
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("/say-settings ", window, cx);
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
        assert_eq!(window.find("voice-panel-popup").expanded(), Some(true));
        window.click("reading-voice-adam", cx);
        window.render_frame(cx);
        window.click(("say-speed", 125_usize), cx);
    })
    .unwrap();
    let requested: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(
        requested.contains(&Command::Voice(VoiceCommand::SetReadingVoice(
            ReadingVoice::Adam
        )))
    );
    assert!(requested.contains(&Command::Voice(VoiceCommand::SetSpeed(125))));

    state.reading_voice = ReadingVoice::Adam;
    state.speed_percent = 125;
    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(state.clone())))
        .unwrap();
    settle(cx);
    let text = "Dinner will be ready at seven.\nBring the salad.";
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft(&format!("/say {text}"), window, cx);
            shell.submit_composer(window, cx);
        });
    })
    .unwrap();
    assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
        matches!(command, Command::Voice(VoiceCommand::Speak { text: spoken, .. }) if spoken == text)
    }));

    state.activity = VoiceActivity::Speaking;
    state.message_id = Some("say-playback".into());
    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(state)))
        .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("voice-stop").visible());
        window.click("voice-stop", cx);
        window.remove_window();
    })
    .unwrap();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok())
            .any(|command| command == Command::Voice(VoiceCommand::Stop))
    );
}
