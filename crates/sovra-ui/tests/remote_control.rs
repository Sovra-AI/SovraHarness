//! Phone input uses native controls while Development mode remains off.
use gpui_kit::component::Root;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use sovra_core::{
    Command, Event,
    development::UiRequest,
    group::DeviceId,
    remote_control::{
        ErrorCode, PairedPhone, RemoteCommand, RemoteEvent, RemoteFailure, RemoteState,
    },
};
use sovra_runtime::Client;
use sovra_ui::Shell;
use std::time::{Duration, Instant};

const ID: DeviceId = DeviceId([1; 32]);

fn deliver(cx: &mut TestAppContext, events: &async_channel::Sender<Event>, event: RemoteEvent) {
    events
        .send_blocking(Event::RemoteControl(Box::new(event)))
        .expect("UI event channel");
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
}

pub(super) fn pair(cx: &mut TestAppContext, events: &async_channel::Sender<Event>) {
    deliver(cx, events, RemoteEvent::State(active()));
}

pub(super) fn request(
    cx: &mut TestAppContext,
    events: &async_channel::Sender<Event>,
    commands: &async_channel::Receiver<Command>,
    revision: Option<&str>,
    request: UiRequest,
) -> Result<serde_json::Value, RemoteFailure> {
    observe_request(cx, events, commands, revision, request, |_| {})
}

/// [`request`], and everything else the window asked of Sovra before it answered.
fn request_and_the_rest(
    cx: &mut TestAppContext,
    events: &async_channel::Sender<Event>,
    commands: &async_channel::Receiver<Command>,
    revision: Option<&str>,
    request: UiRequest,
) -> (Result<serde_json::Value, RemoteFailure>, Vec<Command>) {
    let mut rest = Vec::new();
    let answer = observe_request(cx, events, commands, revision, request, |command| {
        rest.push(command);
    });
    (answer, rest)
}

/// [`request`], with a look at each other thing the window asks of Sovra as it does.
fn observe_request(
    cx: &mut TestAppContext,
    events: &async_channel::Sender<Event>,
    commands: &async_channel::Receiver<Command>,
    revision: Option<&str>,
    request: UiRequest,
    mut observe: impl FnMut(Command),
) -> Result<serde_json::Value, RemoteFailure> {
    deliver(
        cx,
        events,
        RemoteEvent::UiRequest {
            generation: ID,
            phone: ID,
            session: ID,
            request_id: 1,
            revision: revision.map(str::to_owned),
            request,
            deadline: Instant::now() + Duration::from_secs(3),
        },
    );
    loop {
        match commands.try_recv().expect("reply") {
            Command::RemoteControl(RemoteCommand::UiReply { result, .. }) => return result,
            command => observe(command),
        }
    }
}

/// What a phone reads of the chat that was saved last: its messages, with every plan as
/// a card that waits for an answer.
fn read_by_a_phone(saved: &[Command]) -> serde_json::Value {
    use sovra_core::remote_control::{data, workflow_pages::add_plans};
    use sovra_core::workflow_builder::PlanStanding;

    let thread = saved
        .iter()
        .rev()
        .find_map(|command| match command {
            Command::SaveChatThread { thread } => Some(thread),
            _ => None,
        })
        .expect("the chat is saved, and a phone reads what is saved");
    let mut page = data::messages(thread, None, None, &[]);
    add_plans(&mut page, thread, |_| Some(PlanStanding::Waiting));
    page
}

fn active() -> RemoteState {
    RemoteState {
        generation: Some(ID),
        connected_phone: Some(ID),
        session: Some(ID),
        phones: vec![PairedPhone {
            device: ID,
            name: "Test phone".into(),
        }],
        ..RemoteState::default()
    }
}

#[gpui_kit::test]
fn phone_composes_a_chat_and_local_disconnect_rejects_queued_state_and_input(
    cx: &mut TestAppContext,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    assert!(request(cx, &events, &commands, None, UiRequest::Inspect {}).is_err());
    deliver(cx, &events, RemoteEvent::State(active()));
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let elements = snapshot["elements"].as_array().unwrap();
    // A phone away from home gets this through a throttled public relay every couple
    // of seconds: targets are short stand-ins, not the control's whole path, and a
    // state the control does not expose is left out instead of sent as `null`.
    assert!(elements.len() > 20, "{} elements", elements.len());
    for element in elements {
        let target = element["target"].as_str().unwrap();
        assert_eq!(target.len(), 16, "{target}");
        assert!(element.as_object().unwrap().values().all(|v| !v.is_null()));
    }
    let bytes = snapshot.to_string().len();
    assert!(
        bytes < elements.len() * 260,
        "{bytes} bytes for {} elements",
        elements.len()
    );
    // The phone already holds this view: the answer is a few bytes, not the window again.
    let again = request(
        cx,
        &events,
        &commands,
        snapshot["view"].as_str(),
        UiRequest::Inspect {},
    )
    .unwrap();
    assert_eq!(
        again,
        serde_json::json!({"unchanged": true, "view": snapshot["view"]})
    );
    // A phone holding an older view, or none, gets the whole window.
    let full = request(cx, &events, &commands, Some("old"), UiRequest::Inspect {}).unwrap();
    assert_eq!(full, snapshot);
    let composer = elements
        .iter()
        .find(|element| element["label"] == "Message Sovra")
        .unwrap()["target"]
        .as_str()
        .unwrap()
        .to_owned();
    // A target that is not in the view the phone names is refused, never guessed.
    assert_eq!(
        request(
            cx,
            &events,
            &commands,
            snapshot["revision"].as_str(),
            UiRequest::Click {
                target: "0000000000000000".into()
            }
        )
        .unwrap_err()
        .code,
        ErrorCode::StaleObservation
    );
    assert_eq!(
        request(
            cx,
            &events,
            &commands,
            Some("old"),
            UiRequest::Click {
                target: composer.clone()
            }
        )
        .unwrap_err()
        .code,
        ErrorCode::StaleObservation
    );
    request(
        cx,
        &events,
        &commands,
        snapshot["revision"].as_str(),
        UiRequest::Click { target: composer },
    )
    .unwrap();
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    request(
        cx,
        &events,
        &commands,
        snapshot["revision"].as_str(),
        UiRequest::Type {
            text: "Phone control test".into(),
        },
    )
    .unwrap();
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    assert!(!snapshot.to_string().contains("Phone control test"));
    request(
        cx,
        &events,
        &commands,
        snapshot["revision"].as_str(),
        UiRequest::Key {
            key: "enter".into(),
        },
    )
    .unwrap();
    cx.update(|cx| {
        assert!(!shell.read(cx).workspace().development.enabled);
        assert!(
            shell
                .read(cx)
                .workspace()
                .messages
                .iter()
                .any(|message| message.text == "Phone control test")
        );
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("remote-control-badge", cx);
        window.render_frame(cx);
        window.click(
            gpui_kit::SharedString::from(format!("remote-control-disconnect-{}", ID.to_hex())),
            cx,
        );
    })
    .unwrap();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok())
            .any(|command| command == Command::RemoteControl(RemoteCommand::Forget { device: ID }))
    );
    // An earlier network status was already queued when Disconnect was clicked locally.
    deliver(cx, &events, RemoteEvent::State(active()));
    assert_eq!(
        request(cx, &events, &commands, None, UiRequest::Inspect {})
            .unwrap_err()
            .code,
        ErrorCode::Disabled
    );
}

#[gpui_kit::test]
fn phone_photo_targets_the_open_chat_and_appears_in_the_draft(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let _window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    deliver(cx, &events, RemoteEvent::State(active()));
    let view = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    assert_eq!(view["photo_input"], true);
    let photo = |chat: &str| UiRequest::AttachPhoto {
        chat: chat.into(),
        jpeg: sovra_core::development::PhonePhoto("/9j/".into()),
    };
    let revision = view["revision"].as_str();
    assert_eq!(
        request(cx, &events, &commands, revision, photo("wrong-chat"))
            .unwrap_err()
            .code,
        ErrorCode::InvalidRequest
    );
    let chat = view["chat_session"].as_str().unwrap();
    request(cx, &events, &commands, revision, photo(chat)).unwrap();
    let draft = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    assert_eq!(draft["attachment_notice"], "Getting attachments ready…");
    // A text-only send must not submit a file the phone didn't request.
    let error = request(
        cx,
        &events,
        &commands,
        draft["revision"].as_str(),
        UiRequest::SendChat {
            chat: Some(chat.into()),
            text: "Only these words".into(),
            expect_attachments: false,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    let draft = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    assert_eq!(draft["attachment_notice"], "Getting attachments ready…");
    assert!(
        draft["elements"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["composer_action"] == "remove")
    );
}

#[gpui_kit::test]
fn settings_restores_the_name_and_keeps_a_draft_across_phone_updates(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
    });
    let state = RemoteState {
        computer_name: Some("Home".into()),
        ..RemoteState::default()
    };
    deliver(cx, &events, RemoteEvent::State(state.clone()));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        crate::nav::click_in_sidebar(window, "nav-settings", cx);
        window.render_frame(cx);
        window.click("settings-this-computer", cx);
        window.render_frame(cx);
        assert_eq!(window.find_by_label("Computer name").value(), Some("Home"));
        window.click("remote-computer-name", cx);
        window.press("end", cx);
        window.input(" office", cx);
    })
    .unwrap();
    deliver(cx, &events, RemoteEvent::State(state));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("remote-save-name", cx);
        window.render_frame(cx);
        assert!(window.find("remote-control-section").visible());
    })
    .unwrap();
    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::RemoteControl(command) => Some(command),
            _ => None,
        })
        .collect();
    assert_eq!(
        sent,
        [RemoteCommand::SaveComputerName("Home office".into())]
    );
}

#[gpui_kit::test]
fn remote_control_skill_starts_without_a_model(cx: &mut TestAppContext) {
    let (client, commands, _) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("chat-composer-input", cx);
        window.input("/remote-control", cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(window.find("chat-skill-help").visible());
        assert!(window.try_find("remote-control-section").is_none());
        window.click("help-open-action", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("remote-control-section").visible());
        window.click("remote-computer-name", cx);
        window.input("Work", cx);
        window.click("remote-save-name", cx);
        window.click("remote-control-toggle", cx);
    })
    .unwrap();
    let commands: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(
        commands.contains(&Command::RemoteControl(RemoteCommand::SaveComputerName(
            "Work".into()
        )))
    );
    assert!(commands.contains(&Command::RemoteControl(RemoteCommand::Start)));
    assert!(
        commands.contains(&Command::RemoteControl(RemoteCommand::NamedPairing(
            "Work".into()
        )))
    );
    assert!(!commands.iter().any(|command| matches!(
        command,
        Command::RunPrompt { .. } | Command::RunWithFiles { .. }
    )));
}

/// A phone lists this computer's chats from its records, not the window, so it has to be
/// told which one the window shows: that is where its typing goes. While phone control is
/// on, the shell reports the conversation on screen once, then again only when the person
/// switches; while it is off nothing is sent.
#[gpui_kit::test]
fn the_window_tells_a_phone_which_conversation_it_shows(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    let shown = || {
        std::iter::from_fn(|| commands.try_recv().ok())
            .filter_map(|command| match command {
                Command::ConversationShown { session_id } => Some(session_id),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    cx.run_until_parked();
    assert!(
        shown().is_empty(),
        "nothing is sent while phone control is off"
    );
    deliver(cx, &events, RemoteEvent::State(active()));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(
        shown().len(),
        1,
        "turning phone control on reports the conversation on screen"
    );

    let mut saved = sovra_core::ChatThread::new("saved-chat", sovra_core::Timestamp(1));
    let mut message = sovra_core::ChatMessage::user("u1", "Plan my week", "");
    message.attachments.push(sovra_core::files::Attachment {
        id: "plan".into(),
        name: "Weekly plan.pdf".into(),
        mime_type: "application/pdf".into(),
        size_bytes: 27,
        purpose: sovra_core::files::ModelPurpose::Documents,
        sections: 1,
        note: None,
        thumbnail: vec![],
    });
    saved.messages = vec![message];
    events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![saved],
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        shown().is_empty(),
        "nothing is resent while nothing changed"
    );

    shell.update(cx, |shell, cx| shell.select_thread("saved-chat", cx));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(shown(), ["saved-chat"], "switching reports the new one");
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let bubble = snapshot["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["role"] == "Comment" && e["label"] == "Plan my week")
        .unwrap();
    assert_eq!(
        bubble["attachments"],
        serde_json::json!([{"id":"plan","name":"Weekly plan.pdf","mime":"application/pdf"}])
    );
}

#[gpui_kit::test]
fn a_phone_keeps_a_long_reply_whose_start_has_scrolled_away(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    deliver(cx, &events, RemoteEvent::State(active()));
    // Code blocks split a reply into parts; this one is many windows tall.
    let story = (1..=40)
        .map(|n| format!("Paragraph {n} of the story.\n\n```\ncode line {n}\n```\n"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut saved = sovra_core::ChatThread::new("long-chat", sovra_core::Timestamp(1));
    saved.messages = vec![
        sovra_core::ChatMessage::user("u1", "Tell me a long story", ""),
        sovra_core::ChatMessage::assistant("a1", story, "", Vec::new()),
    ];
    events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![saved],
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
    shell.update(cx, |shell, cx| shell.select_thread("long-chat", cx));
    // The reply's text is laid out over a few frames before its height is known.
    for _ in 0..8 {
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
    }
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let elements = snapshot["elements"].as_array().unwrap();
    // The chat opens at its end: the request and the reply's first part are far above.
    assert!(
        !elements
            .iter()
            .any(|e| e["visible"] == true && e["role"] == "Comment"),
        "the window is at the end of the chat"
    );
    let replies: Vec<_> = elements
        .iter()
        .filter(|e| e["visible"] == true && e["role"] == "Article")
        .collect();
    assert_eq!(replies.len(), 1, "one bubble for the reply: {replies:?}");
    assert_eq!(replies[0]["message_id"], "a1");
    let text = replies[0]["label"].as_str().unwrap();
    assert!(text.starts_with("Paragraph 1 of the story."), "{text}");
    assert!(text.contains("Paragraph 40 of the story."), "{text}");
    assert!(
        elements
            .iter()
            .all(|e| e.get("chat_segment_index").is_none()),
        "the phone is not sent the working field"
    );
}

#[gpui_kit::test]
fn a_phone_cannot_start_read_aloud(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    let mut thread = sovra_core::ChatThread::new("voice-remote", sovra_core::Timestamp(1));
    thread.messages.push(sovra_core::ChatMessage::user(
        "question",
        "When is dinner?",
        "Earlier",
    ));
    events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![thread],
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
    shell.update(cx, |shell, cx| shell.select_thread("voice-remote", cx));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    while commands.try_recv().is_ok() {}
    deliver(cx, &events, RemoteEvent::State(active()));
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let target = snapshot["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|element| element["label"] == "Read this message aloud")
        .unwrap()["target"]
        .as_str()
        .unwrap()
        .to_owned();
    deliver(
        cx,
        &events,
        RemoteEvent::UiRequest {
            generation: ID,
            phone: ID,
            session: ID,
            request_id: 9,
            revision: snapshot["revision"].as_str().map(str::to_owned),
            request: UiRequest::Click { target },
            deadline: Instant::now() + Duration::from_secs(3),
        },
    );
    let mut replied = false;
    let mut spoken = false;
    while let Ok(command) = commands.try_recv() {
        match command {
            Command::RemoteControl(RemoteCommand::UiReply { result, .. }) => {
                result.expect("the phone click is acknowledged");
                replied = true;
            }
            Command::Voice(_) => spoken = true,
            _ => {}
        }
    }
    assert!(replied);
    assert!(!spoken, "a phone must not start read aloud");
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn phone_inspection_updates_a_team_card_even_before_the_reply(cx: &mut TestAppContext) {
    use sovra_core::teams::{TeamActivity, default_team};
    use sovra_core::{AgUiEvent, LiveActivity, Speaker};

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
    });
    deliver(cx, &events, RemoteEvent::State(active()));
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let session_id = snapshot["chat_session"].as_str().unwrap().to_owned();
    let members = default_team();
    let helper = members.iter().find(|member| member.id == "priya").unwrap();
    let ids = std::slice::from_ref(&helper.id);
    let mut team = TeamActivity::new(1, &members, ids);
    let publish = |event| {
        events
            .send_blocking(Event::AgUi {
                session_id: session_id.clone(),
                event,
            })
            .unwrap();
    };

    publish(AgUiEvent::RunStarted {
        run_id: "team-test".into(),
    });
    publish(AgUiEvent::ActivitySnapshot {
        message_id: "test-board".into(),
        activity: LiveActivity::Team(team.clone()),
    });
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    let waiting = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let board = waiting["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["message_id"] == "test-board")
        .expect("board in the transcript");
    assert_eq!(board["activity_cards"][0]["rows"][0]["state"], "Waiting");

    team.start_together(ids);
    publish(AgUiEvent::ActivitySnapshot {
        message_id: "test-board".into(),
        activity: LiveActivity::Team(team),
    });
    publish(AgUiEvent::SubagentStarted {
        subagent_run_id: "priya-run".into(),
        name: helper.id.clone(),
        description: helper.role.clone(),
        speaker: Speaker {
            member_id: helper.id.clone(),
            name: helper.name.clone(),
            icon: helper.icon.clone(),
            role: helper.role.clone(),
        },
    });
    publish(AgUiEvent::TextMessageStart {
        message_id: "priya-reply".into(),
        subagent_run_id: Some("priya-run".into()),
    });
    publish(AgUiEvent::TextMessageContent {
        message_id: "priya-reply".into(),
        delta: "Make a welcome sign.".into(),
    });
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();

    let working = request(
        cx,
        &events,
        &commands,
        waiting["view"].as_str(),
        UiRequest::Inspect {},
    )
    .unwrap();
    let rows = working["elements"].as_array().unwrap();
    let board = rows
        .iter()
        .find(|row| row["message_id"] == "test-board")
        .unwrap();
    assert_eq!(board["activity_cards"][0]["rows"][0]["state"], "Working");
    let reply = rows
        .iter()
        .find(|row| row["message_id"] == "priya-reply")
        .unwrap();
    assert_eq!(reply["speaker"]["name"], "Priya");
    assert_eq!(reply["label"], "Make a welcome sign.");
}

#[gpui_kit::test]
fn phone_refresh_cannot_pull_desktop_back_to_a_failed_chat(cx: &mut TestAppContext) {
    use sovra_core::NavTab;

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(1400.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    deliver(cx, &events, RemoteEvent::State(active()));
    let session_id = cx
        .update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.send_prompt_text("What can you do?", window, cx);
            });
            shell.read(cx).workspace().session_id.clone()
        })
        .unwrap();
    events
        .send_blocking(Event::AgentError {
            session_id: session_id.clone(),
            message: "model.unavailable: OpenRouter chat stream could not be read".into(),
        })
        .unwrap();
    cx.run_until_parked();

    let phone_click = |cx: &mut TestAppContext, label: &str| {
        let view = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
        let button = view["elements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["role"] == "Button" && e["label"] == label && e["visible"] == true)
            .expect("visible sidebar button");
        request(
            cx,
            &events,
            &commands,
            view["revision"].as_str(),
            UiRequest::Click {
                target: button["target"].as_str().unwrap().to_owned(),
            },
        )
    };
    for (target, tab) in [
        ("nav-settings", NavTab::Settings),
        ("nav-skills", NavTab::Skills),
    ] {
        let chat = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
        assert_eq!(chat["photo_input"], true);
        cx.update_window(window.into(), |_, window, cx| {
            crate::nav::click_in_sidebar(window, target, cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).workspace().active_tab, tab);
        })
        .unwrap();
        // A phone left on Chat inspects again and clicks Chat once when it loses the composer.
        cx.executor().advance_clock(Duration::from_secs(2));
        let result = phone_click(cx, "Chat");
        cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, tab));
        assert_eq!(result.unwrap_err().code, ErrorCode::InvalidRequest);
        // A second, deliberate visit still works.
        phone_click(cx, "Chat").unwrap();
        cx.update(|cx| {
            let state = shell.read(cx).workspace();
            assert_eq!(state.active_tab, NavTab::Chat);
            assert_eq!(state.session_id, session_id);
            assert!(state.messages.last().unwrap().text.contains("OpenRouter"));
        });
    }
    // A phone-driven switch is never treated as competing with the desktop.
    phone_click(cx, "Skills").unwrap();
    phone_click(cx, "Chat").unwrap();
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat));

    // Code has the same automatic return. The phone controls must stay reachable.
    phone_click(cx, "Code").unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("remote-control-badge", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(
        phone_click(cx, "Code").unwrap_err().code,
        ErrorCode::InvalidRequest
    );
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Settings));

    phone_click(cx, "Chat").unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        crate::nav::click_in_sidebar(window, "nav-projects", cx);
        window.render_frame(cx);
    })
    .unwrap();
    // A later tap needs no retry even if the phone never tried an automatic return.
    cx.executor().advance_clock(Duration::from_secs(30));
    phone_click(cx, "Chat").unwrap();
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat));
}

#[gpui_kit::test]
fn phone_bare_skill_commands_open_desktop_pages_while_local_bare_commands_show_help(
    cx: &mut TestAppContext,
) {
    use sovra_core::NavTab;

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    deliver(cx, &events, RemoteEvent::State(active()));

    // A paired phone sends `/groups ` + Enter when the person taps "Open Groups"
    // from the phone's own Skill Help panel. Desktop must open Groups directly
    // instead of reopening desktop skill help.
    let send_from_phone = |cx: &mut TestAppContext, command: &str| {
        let view = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
        let composer = view["elements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|el| el["label"] == "Message Sovra")
            .expect("chat composer")["target"]
            .as_str()
            .unwrap()
            .to_owned();
        let rev = view["revision"].as_str().unwrap().to_owned();
        request(
            cx,
            &events,
            &commands,
            Some(&rev),
            UiRequest::Click { target: composer },
        )
        .unwrap();
        let after_click = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
        request(
            cx,
            &events,
            &commands,
            after_click["revision"].as_str(),
            UiRequest::Type {
                text: command.into(),
            },
        )
        .unwrap();
        let after_type = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
        request(
            cx,
            &events,
            &commands,
            after_type["revision"].as_str(),
            UiRequest::Key {
                key: "enter".into(),
            },
        )
        .unwrap();
    };

    send_from_phone(cx, "/groups ");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Groups);
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
        window.render_frame(cx);
    })
    .unwrap();

    // Bare `/models` (even without trailing space) sent from the phone opens Models.
    send_from_phone(cx, "/models");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Models);
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
        window.render_frame(cx);
    })
    .unwrap();

    // Local desktop typing `/groups` + Enter still shows local skill help in Chat.
    cx.update_window(window.into(), |_, window, cx| {
        window.click("chat-composer-input", cx);
        window.input("/groups", cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
        assert!(window.find("chat-skill-help").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn phone_project_chats_keep_their_drafts_and_send_to_the_observed_project(cx: &mut TestAppContext) {
    use sovra_core::projects::{ProjectBook, ProjectCommand, ProjectEvent};
    use sovra_core::{NavTab, Timestamp};

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    let mut book = ProjectBook::default();
    book.create("kitchen", "Kitchen refit", Timestamp(1))
        .unwrap();
    book.create("garden", "Garden", Timestamp(1)).unwrap();
    events
        .send_blocking(Event::Projects(ProjectEvent::Loaded(book.all().to_vec())))
        .unwrap();
    pair(cx, &events);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("Desktop draft", window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    let inspect = |cx: &mut TestAppContext| {
        request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap()
    };
    let open = |project: &str, chat: Option<&str>| UiRequest::OpenProjectChat {
        project: project.into(),
        chat: chat.map(str::to_owned),
    };
    let send = |chat: Option<&str>| UiRequest::SendChat {
        chat: chat.map(str::to_owned),
        text: "How much paint do we need?".into(),
        expect_attachments: false,
    };
    let first = inspect(cx);
    let original = first["chat_session"].as_str().unwrap();
    assert!(first.get("chat_project").is_none());
    assert_eq!(
        request(cx, &events, &commands, Some("old"), open("kitchen", None))
            .unwrap_err()
            .code,
        ErrorCode::StaleObservation
    );
    for bad in [open("missing", None), open("kitchen", Some(original))] {
        assert_eq!(
            request(cx, &events, &commands, first["revision"].as_str(), bad)
                .unwrap_err()
                .code,
            ErrorCode::InvalidRequest
        );
    }
    let mut linked = None;
    let opened = observe_request(
        cx,
        &events,
        &commands,
        first["revision"].as_str(),
        open("kitchen", None),
        |cmd| {
            if let Command::Projects(ProjectCommand::AddChat { id, session_id }) = cmd {
                assert_eq!(id, "kitchen");
                linked = Some(session_id);
            }
        },
    )
    .unwrap();
    let chat = opened["chat_session"].as_str().unwrap();
    assert_ne!(chat, original);
    assert_eq!(linked.as_deref(), Some(chat));
    assert_eq!(opened["project"], "kitchen");
    let view = inspect(cx);
    assert_eq!(view["chat_session"], chat);
    assert_eq!(view["chat_project"], "kitchen");
    assert_eq!(view["chat_project_name"], "Kitchen refit");
    assert_eq!(view["active_tab"], NavTab::Projects.label());
    assert_eq!(view["photo_input"], true);
    for bad in [open("garden", Some(chat)), send(Some(original)), send(None)] {
        assert_eq!(
            request(cx, &events, &commands, view["revision"].as_str(), bad)
                .unwrap_err()
                .code,
            ErrorCode::InvalidRequest
        );
    }
    let mut sent = false;
    let reply = observe_request(
        cx,
        &events,
        &commands,
        view["revision"].as_str(),
        send(Some(chat)),
        |cmd| {
            if let Command::RunPrompt {
                session_id,
                prompt,
                context,
            } = cmd
            {
                assert_eq!(session_id, chat);
                assert_eq!(prompt, "How much paint do we need?");
                assert_eq!(context.unwrap().expected_project(), Some("kitchen"));
                sent = true;
            }
        },
    )
    .unwrap();
    assert!(sent);
    assert_eq!(reply["chat_session"], chat);
    let generating = inspect(cx);
    assert_eq!(generating["chat_project"], "kitchen");
    assert_eq!(generating["chat_project_name"], "Kitchen refit");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("composer-stop-btn").visible());
        crate::nav::click_in_sidebar(window, "nav-chat", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find_by_label("Message Sovra").value(),
            Some("Desktop draft")
        );
    })
    .unwrap();
    let regular = inspect(cx);
    assert_eq!(regular["chat_session"], original);
    assert!(regular.get("chat_project").is_none());
    request(
        cx,
        &events,
        &commands,
        regular["revision"].as_str(),
        open("kitchen", Some(chat)),
    )
    .unwrap();
    let resumed = inspect(cx);
    assert_eq!(resumed["chat_session"], chat);
    assert_eq!(resumed["chat_project"], "kitchen");
    assert!(
        resumed["elements"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["label"] == "How much paint do we need?" && e["message_id"].is_string())
    );
}

#[gpui_kit::test]
fn paired_phone_cannot_confirm_a_local_folder_or_start_a_project_recording(
    cx: &mut TestAppContext,
) {
    use sovra_core::projects::{ProjectBook, ProjectCommand, ProjectEvent};

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1600.), px(1000.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    let project = ProjectBook::default()
        .create("kitchen", "Kitchen refit", sovra_core::Timestamp(1))
        .unwrap();
    events
        .send_blocking(Event::Projects(ProjectEvent::Loaded(vec![project])))
        .unwrap();
    pair(cx, &events);
    let inspect = |cx: &mut TestAppContext| {
        request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap()
    };
    let phone_press = |cx: &mut TestAppContext, view: &serde_json::Value, label: &str| {
        let target = view["elements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["visible"] == true && e["label"] == label)
            .unwrap_or_else(|| panic!("missing {label}"))["target"]
            .as_str()
            .unwrap();
        let check = |command| {
            assert!(!matches!(
                command,
                Command::Projects(ProjectCommand::AddPaths { .. } | ProjectCommand::Recording(_))
            ));
        };
        observe_request(
            cx,
            &events,
            &commands,
            view["revision"].as_str(),
            UiRequest::Click {
                target: target.into(),
            },
            check,
        )
        .unwrap();
        while let Ok(command) = commands.try_recv() {
            check(command);
        }
    };
    let path = if cfg!(windows) {
        r"C:\Users\Ann\Reports"
    } else {
        "/home/Ann/Reports"
    };
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft(
                &format!("@project Kitchen refit: add this folder {path}"),
                window,
                cx,
            );
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    let review = inspect(cx);
    phone_press(cx, &review, "Add to this project");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("project-source-confirm").visible());
        window.click("project-source-cancel", cx);
        shell.update(cx, |shell, cx| shell.fill_composer_draft("", window, cx));
    })
    .unwrap();
    let view = inspect(cx);
    request(
        cx,
        &events,
        &commands,
        view["revision"].as_str(),
        UiRequest::SendChat {
            chat: Some(view["chat_session"].as_str().unwrap().into()),
            text: "Record screen".into(),
            expect_attachments: false,
        },
    )
    .unwrap();
    let options = inspect(cx);
    phone_press(cx, &options, "Start recording · Screen");
}

#[gpui_kit::test]
fn atomic_send_chat_submits_multiline_and_bare_skill_with_guards(cx: &mut TestAppContext) {
    use sovra_core::NavTab;

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    deliver(cx, &events, RemoteEvent::State(active()));

    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let rev = snapshot["revision"].as_str().unwrap().to_owned();
    let chat_id = snapshot["chat_session"].as_str().unwrap().to_owned();

    // Stale revision is rejected.
    assert_eq!(
        request(
            cx,
            &events,
            &commands,
            Some("stale"),
            UiRequest::SendChat {
                chat: Some(chat_id.clone()),
                text: "Hello".into(),
                expect_attachments: false,
            }
        )
        .unwrap_err()
        .code,
        ErrorCode::StaleObservation
    );

    // Wrong chat session id is rejected.
    assert_eq!(
        request(
            cx,
            &events,
            &commands,
            Some(&rev),
            UiRequest::SendChat {
                chat: Some("other-chat".into()),
                text: "Hello".into(),
                expect_attachments: false,
            }
        )
        .unwrap_err()
        .code,
        ErrorCode::InvalidRequest
    );

    // Expecting attachments with none staged is rejected.
    assert_eq!(
        request(
            cx,
            &events,
            &commands,
            Some(&rev),
            UiRequest::SendChat {
                chat: Some(chat_id.clone()),
                text: "See photo".into(),
                expect_attachments: true,
            }
        )
        .unwrap_err()
        .code,
        ErrorCode::InvalidRequest
    );

    // A phone's snapshot never includes what someone is typing on the computer.
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("Unsent on the computer", window, cx);
        });
    })
    .unwrap();
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let conflict = request(
        cx,
        &events,
        &commands,
        snapshot["revision"].as_str(),
        UiRequest::SendChat {
            chat: Some(chat_id.clone()),
            text: "A different message".into(),
            expect_attachments: false,
        },
    )
    .unwrap_err();
    assert_eq!(conflict.code, ErrorCode::InvalidRequest);
    assert!(conflict.message.contains("draft"));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find_by_label("Message Sovra").value(),
            Some("Unsent on the computer")
        );
        shell.update(cx, |shell, cx| shell.fill_composer_draft("", window, cx));
    })
    .unwrap();

    // Multi-line message submits in one round-trip with no notice.
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let rev = snapshot["revision"].as_str().unwrap().to_owned();
    let reply = request(
        cx,
        &events,
        &commands,
        Some(&rev),
        UiRequest::SendChat {
            chat: Some(chat_id.clone()),
            text: "Line one\nLine two".into(),
            expect_attachments: false,
        },
    )
    .unwrap();
    assert_eq!(reply["delivered"], true);
    assert_eq!(reply["chat_session"], chat_id);
    assert!(reply.get("notice").is_none());
    cx.update(|cx| {
        assert!(
            shell
                .read(cx)
                .workspace()
                .messages
                .iter()
                .any(|message| message.text == "Line one\nLine two")
        );
    });

    // An invalid @project mention returns delivered: true with a refusal notice.
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let rev = snapshot["revision"].as_str().unwrap().to_owned();
    let missing = request(
        cx,
        &events,
        &commands,
        Some(&rev),
        UiRequest::SendChat {
            chat: Some(chat_id.clone()),
            text: "@project Missing: hello".into(),
            expect_attachments: false,
        },
    )
    .unwrap();
    assert_eq!(missing["delivered"], true);
    assert!(missing["notice"].as_str().is_some_and(|n| !n.is_empty()));
    // The person clears the refused message before the next request.
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.fill_composer_draft("", window, cx));
    })
    .unwrap();

    // A phone cannot run /remote-control to change phone access settings.
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let rev = snapshot["revision"].as_str().unwrap().to_owned();
    let remote_reply = request(
        cx,
        &events,
        &commands,
        Some(&rev),
        UiRequest::SendChat {
            chat: None,
            text: "/remote-control".into(),
            expect_attachments: false,
        },
    )
    .unwrap();
    assert_eq!(remote_reply["delivered"], true);
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat));
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.fill_composer_draft("", window, cx));
    })
    .unwrap();

    // A bare /skill allowed from a phone runs immediately instead of only staging a chip.
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let rev = snapshot["revision"].as_str().unwrap().to_owned();
    let skill_reply = request(
        cx,
        &events,
        &commands,
        Some(&rev),
        UiRequest::SendChat {
            chat: None,
            text: "/projects".into(),
            expect_attachments: false,
        },
    )
    .unwrap();
    assert_eq!(skill_reply["delivered"], true);
    assert!(skill_reply.get("notice").is_none());
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Projects));

    // Return to Chat, leave for Settings locally, and verify PhoneNavigation guards SendChat.
    cx.update_window(window.into(), |_, window, cx| {
        crate::nav::click_in_sidebar(window, "nav-chat", cx);
        window.render_frame(cx);
        crate::nav::click_in_sidebar(window, "nav-settings", cx);
        window.render_frame(cx);
    })
    .unwrap();
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let rev = snapshot["revision"].as_str().unwrap().to_owned();
    // Neither a mismatched chat nor an attachment check may consume the
    // navigation guard protecting the computer's newly opened Settings page.
    let wrong_chat = request(
        cx,
        &events,
        &commands,
        Some(&rev),
        UiRequest::SendChat {
            chat: Some("another-chat".into()),
            text: "Still on Settings".into(),
            expect_attachments: false,
        },
    )
    .unwrap_err();
    assert_eq!(wrong_chat.code, ErrorCode::InvalidRequest);
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Settings));
    assert_eq!(
        request(
            cx,
            &events,
            &commands,
            Some(&rev),
            UiRequest::SendChat {
                chat: Some(chat_id.clone()),
                text: "With file".into(),
                expect_attachments: true,
            }
        )
        .unwrap_err()
        .code,
        ErrorCode::InvalidRequest
    );
    // First normal SendChat is declined by PhoneNavigation guard; second switches back.
    assert_eq!(
        request(
            cx,
            &events,
            &commands,
            Some(&rev),
            UiRequest::SendChat {
                chat: Some(chat_id.clone()),
                text: "Come back".into(),
                expect_attachments: false,
            }
        )
        .unwrap_err()
        .code,
        ErrorCode::InvalidRequest
    );
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Settings));
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let rev = snapshot["revision"].as_str().unwrap().to_owned();
    let second = request(
        cx,
        &events,
        &commands,
        Some(&rev),
        UiRequest::SendChat {
            chat: Some(chat_id),
            text: "Come back".into(),
            expect_attachments: false,
        },
    )
    .unwrap();
    assert_eq!(second["delivered"], true);
    cx.update(|cx| {
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
        assert!(
            shell
                .read(cx)
                .workspace()
                .queued_prompts
                .iter()
                .any(|prompt| prompt == "Come back")
        );
    });
}

/// A phone asks for a workflow in one message. It goes to Sovra's helper in the chat the
/// answer names, as if it was typed there: the person sees their words in that chat at
/// once, and then the helper's plan as a card. The page's own way into Chat, pressed here
/// at the computer, leaves the shortcut waiting in the message box, which is a draft like
/// any other: a message sent over it is refused in words. The shortcut sent alone opens
/// the page. Pressed on the phone it is no draft, which `styling/phone_words.rs` goes
/// through.
#[gpui_kit::test]
fn a_phone_asks_for_a_workflow_in_one_message(cx: &mut TestAppContext) {
    use sovra_core::workflow_builder::{Plan, PlanCard, PlanId};
    use sovra_core::{AgUiWidget, NavTab};

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    deliver(cx, &events, RemoteEvent::State(active()));
    let send = |cx: &mut TestAppContext, text: &str| {
        let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
        request_and_the_rest(
            cx,
            &events,
            &commands,
            snapshot["revision"].as_str(),
            UiRequest::SendChat {
                chat: None,
                text: text.into(),
                expect_attachments: false,
            },
        )
    };

    let wanted = "Every Monday, read the sales report and tell me what changed";
    let asked = format!("/workflows {wanted}");
    let (reply, meanwhile) = send(cx, &asked);
    let reply = reply.unwrap();
    let chat = reply["chat_session"].as_str().unwrap().to_owned();
    assert_eq!(
        reply,
        serde_json::json!({"delivered": true, "chat_session": chat})
    );
    // The helper is asked, once and in that chat.
    let prompts: Vec<(&str, &str)> = meanwhile
        .iter()
        .filter_map(|command| match command {
            Command::RunPrompt {
                session_id, prompt, ..
            } => Some((session_id.as_str(), prompt.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(prompts, [(chat.as_str(), asked.as_str())]);
    // The person's own words are there to be read before anything answers.
    let page = read_by_a_phone(&meanwhile);
    assert_eq!(page["chat"], chat);
    assert_eq!(page["messages"][0]["from"], "you");
    assert_eq!(page["messages"][0]["text"], asked);

    // The helper answers with a plan, and the phone has it as a card.
    let plan = Plan::checked(
        &[
            "Read the sales report",
            "Compare it",
            "Tell you what changed",
        ]
        .map(str::to_owned),
        &["The report is a file".to_owned()],
    )
    .unwrap();
    for event in [
        Event::AgUiSurface {
            session_id: chat.clone(),
            widget: AgUiWidget::WorkflowPlan(PlanCard::new(PlanId::new("plan-1"), plan)),
        },
        Event::AgentCompleted {
            session_id: chat.clone(),
        },
    ] {
        events.send_blocking(event).unwrap();
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.run_until_parked();
    }
    let saved: Vec<Command> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    let page = read_by_a_phone(&saved);
    let answers: Vec<&serde_json::Value> = page["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| !message["workflow_plans"].is_null())
        .collect();
    assert_eq!(answers.len(), 1, "{page}");
    let card = &answers[0]["workflow_plans"]["plans"][0];
    assert_eq!(card["plan"], "plan-1");
    assert_eq!(card["can_answer"], true);
    assert_eq!(
        card["lines"][2],
        serde_json::json!({"quoted": "Tell you what changed"})
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
        assert_eq!(shell.read(cx).workspace().session_id, chat);
        // Somebody at the computer has begun to describe one more.
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("/workflows ", window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();

    let refused = send(cx, "Every Friday, tidy my downloads").0.unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidRequest);
    assert!(refused.message.contains("draft"), "{}", refused.message);
    let reply = send(cx, "/workflows ").0.unwrap();
    assert_eq!(reply["delivered"], true);
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Workflows));
}

#[gpui_kit::test]
fn atomic_send_code_submits_to_active_session_and_rejects_mismatch(cx: &mut TestAppContext) {
    use sovra_core::code::{CodeCommand, CodeEvent, CodeSessionSummary, PermissionMode};

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let _window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
    });
    deliver(cx, &events, RemoteEvent::State(active()));

    // Without an open code session, SendCode is refused.
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let rev = snapshot["revision"].as_str().unwrap().to_owned();
    assert_eq!(
        request(
            cx,
            &events,
            &commands,
            Some(&rev),
            UiRequest::SendCode {
                session: None,
                text: "Run tests".into(),
            }
        )
        .unwrap_err()
        .code,
        ErrorCode::InvalidRequest
    );

    let after = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    assert_eq!(after["active_tab"], snapshot["active_tab"]);

    let session = CodeSessionSummary {
        feature: None,
        last_active: None,
        number: None,
        thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
        id: "code-1".into(),
        title: "Demo".into(),
        folder: "/tmp/demo".into(),
        mode: PermissionMode::Manual,
        model: None,
        draft: String::new(),
        archived: false,
        device: None,
        language: None,
        worktree_root: None,
        project: None,
        engine: None,
        agent: None,
        surface: sovra_core::code::Surface::Transcript,
    };
    let with_draft = CodeSessionSummary {
        id: "code-draft".into(),
        draft: "Work in progress".into(),
        ..session.clone()
    };
    events
        .send_blocking(Event::Code(CodeEvent::Loaded {
            sessions: vec![session.clone(), with_draft.clone()],
            sandboxed: false,
        }))
        .unwrap();
    events
        .send_blocking(Event::Code(CodeEvent::Opened(with_draft)))
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let conflict = request(
        cx,
        &events,
        &commands,
        snapshot["revision"].as_str(),
        UiRequest::SendCode {
            session: Some("code-draft".into()),
            text: "A different message".into(),
        },
    )
    .unwrap_err();
    assert_eq!(conflict.code, ErrorCode::InvalidRequest);
    assert!(conflict.message.contains("draft"));
    let after = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    assert_eq!(after["active_tab"], snapshot["active_tab"]);

    events
        .send_blocking(Event::Code(CodeEvent::Opened(session)))
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();

    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let rev = snapshot["revision"].as_str().unwrap().to_owned();
    assert_eq!(
        request(
            cx,
            &events,
            &commands,
            Some(&rev),
            UiRequest::SendCode {
                session: Some("wrong-code".into()),
                text: "Run tests".into(),
            }
        )
        .unwrap_err()
        .code,
        ErrorCode::InvalidRequest
    );

    while commands.try_recv().is_ok() {}
    deliver(
        cx,
        &events,
        RemoteEvent::UiRequest {
            generation: ID,
            phone: ID,
            session: ID,
            request_id: 2,
            revision: Some(rev),
            request: UiRequest::SendCode {
                session: Some("code-1".into()),
                text: "Run the test suite".into(),
            },
            deadline: Instant::now() + Duration::from_secs(3),
        },
    );
    let mut sent = Vec::new();
    let mut reply = None;
    while let Ok(command) = commands.try_recv() {
        if let Command::RemoteControl(RemoteCommand::UiReply { result, .. }) = command {
            reply = Some(result.unwrap());
            break;
        }
        sent.push(command);
    }
    let reply = reply.expect("SendCode reply");
    assert_eq!(reply["delivered"], true);
    assert_eq!(reply["code_session"], "code-1");
    assert!(reply.get("notice").is_none());
    assert!(
        sent.contains(&Command::Code(CodeCommand::Send {
            session_id: "code-1".into(),
            prompt: "Run the test suite".into(),
        })),
        "expected CodeCommand::Send, saw {sent:?}"
    );

    events
        .send_blocking(Event::Code(CodeEvent::Attached {
            session_id: "code-1".into(),
            items: vec![sovra_core::code::attach::AttachedItem {
                id: 1,
                name: "local-notes.txt".into(),
                picture: false,
                bytes: 12,
            }],
        }))
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
    let snapshot = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let error = request(
        cx,
        &events,
        &commands,
        snapshot["revision"].as_str(),
        UiRequest::SendCode {
            session: Some("code-1".into()),
            text: "Just text".into(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    assert!(error.message.contains("attachments"));
}

#[gpui_kit::test]
fn inspect_exposes_places_for_paired_phones(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(900.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("shell");
    pair(cx, &events);
    let session_id = shell.read_with(cx, |shell, _| shell.workspace().session_id.clone());
    events
        .send_blocking(Event::AgUiSurface {
            session_id,
            widget: sovra_core::AgUiWidget::Components {
                surface_id: "places".into(),
                version: 1,
                components: vec![sovra_core::UiComponent::Places {
                    places: vec![
                        sovra_core::MapPlace {
                            name: "The Warehouse Gym – Jumeirah Park".into(),
                            area: "Jumeirah Park".into(),
                            description: "Pavilion branch, about 10–15 minutes from JBR.".into(),
                            latitude_micro: sovra_core::latitude_micro(25.0422),
                            longitude_micro: sovra_core::longitude_micro(55.1494),
                        },
                        sovra_core::MapPlace {
                            name: "Boat Avenue".into(),
                            area: "Cherngtalay".into(),
                            description: "Local shops and cafés.".into(),
                            latitude_micro: None,
                            longitude_micro: None,
                        },
                    ],
                }],
            },
        })
        .expect("surface event");
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    let observed = request(cx, &events, &commands, None, UiRequest::Inspect {}).unwrap();
    let row = observed["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|element| element["places"].is_array())
        .expect("message element carries places for phones");
    let places = row["places"].as_array().unwrap();
    assert_eq!(places.len(), 2);
    assert_eq!(places[0]["name"], "The Warehouse Gym – Jumeirah Park");
    assert_eq!(places[0]["area"], "Jumeirah Park");
    assert_eq!(places[0]["latitude"], 25.0422);
    assert_eq!(places[0]["longitude"], 55.1494);
    assert_eq!(places[1]["name"], "Boat Avenue");
    assert!(places[1].get("latitude").is_none());
    assert!(places[1].get("longitude").is_none());
}
