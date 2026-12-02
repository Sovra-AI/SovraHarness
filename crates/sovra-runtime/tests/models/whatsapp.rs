//! The `WhatsApp` link through the real `Client`, with a scripted channel adapter in place
//! of `WhatsApp`'s servers: pairing events reach the UI as status changes, a message in the
//! "Message yourself" chat is answered on the phone, the answer never reaches the chat
//! window, and unlinking logs out and forgets the saved link.

use super::*;
use sovra_core::connections::{
    ANSWER_FAILED_REPLY, ChannelError, ChannelEvent, ChannelSession, ChannelSink,
    ChannelStartOptions, ChatKind, ConnectionCommand, ConnectionEvent, IncomingMessage,
    LinkedDevice, MessagingChannel, WhatsAppStatus,
};

const OWN_CHAT: &str = "447700900123@s.whatsapp.net";

#[derive(Default)]
struct ScriptedChannel {
    sink: Mutex<Option<ChannelSink>>,
    session: Arc<ScriptedSession>,
    starts: AtomicU64,
    forgotten: AtomicU64,
}

#[derive(Default)]
struct ScriptedSession {
    sent: Mutex<Vec<(String, String)>>,
    logged_out: AtomicBool,
    stopped: AtomicBool,
    /// When set, the next `send_text` records the message and then waits.
    hold: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
    /// When set, the session lets the sender choose each message's id and
    /// answers it later, the way `WhatsApp` does.
    confirms: AtomicBool,
    /// Ids the messages went out under, in order, repeats included.
    sent_as: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl MessagingChannel for ScriptedChannel {
    async fn start(
        &self,
        _options: ChannelStartOptions,
        events: ChannelSink,
    ) -> Result<Arc<dyn ChannelSession>, ChannelError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        *self.sink.lock().unwrap() = Some(events);
        Ok(self.session.clone())
    }

    fn has_saved_link(&self) -> bool {
        false
    }

    fn forget(&self) -> Result<(), ChannelError> {
        self.forgotten.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[async_trait::async_trait]
impl ChannelSession for ScriptedSession {
    async fn send_text(&self, chat_jid: &str, text: &str) -> Result<String, ChannelError> {
        let count = {
            let mut sent = self.sent.lock().unwrap();
            sent.push((chat_jid.to_owned(), text.to_owned()));
            sent.len()
        };
        let hold = self.hold.lock().unwrap().take();
        if let Some(hold) = hold {
            let _ = hold.await;
        }
        Ok(format!("SENT{count}"))
    }

    fn new_message_id(&self) -> Option<String> {
        self.confirms
            .load(Ordering::SeqCst)
            .then(|| format!("WIRE{}", self.sent_as.lock().unwrap().len() + 1))
    }

    async fn send_text_as(
        &self,
        chat_jid: &str,
        text: &str,
        message_id: &str,
    ) -> Result<String, ChannelError> {
        self.sent
            .lock()
            .unwrap()
            .push((chat_jid.to_owned(), text.to_owned()));
        self.sent_as.lock().unwrap().push(message_id.to_owned());
        Ok(message_id.to_owned())
    }

    async fn logout(&self) {
        self.logged_out.store(true, Ordering::SeqCst);
    }

    async fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    fn own_chat_jid(&self) -> Option<String> {
        Some(OWN_CHAT.to_owned())
    }
}

impl ScriptedChannel {
    fn emit(&self, event: ChannelEvent) {
        let sink = self.sink.lock().unwrap().clone().expect("link started");
        sink(event);
    }
}

fn messaging_reply(request: &Request, phase: u64) -> Reply {
    let call = |name: &str, arguments: Value| {
        json!({"role":"assistant", "tool_calls":[{
            "index":0,"id":format!("call-{phase}"),"type":"function","function":{"name":name,"arguments":arguments.to_string()}
        }]})
    };
    let (message, finish) = match phase % 5 {
        0 => {
            assert!(
                request.body["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["function"]["name"] == "CommunicationsAgent")
            );
            (
                call(
                    "CommunicationsAgent",
                    json!({"request":"Prepare a WhatsApp note to me: Bring the shopping list."}),
                ),
                "tool_calls",
            )
        }
        1 => (call("messaging_status", json!({})), "tool_calls"),
        2 => (
            call(
                "prepare_message",
                json!({"channel":"whats_app","recipient":"me","text":"Bring the shopping list."}),
            ),
            "tool_calls",
        ),
        _ => (
            json!({"role":"assistant","content":"Please review the message and press Send in chat."}),
            "stop",
        ),
    };
    if request.body["stream"] == true {
        Reply {
            status: 200,
            content_type: "text/event-stream",
            tail: None,
            body: format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"id":"c","object":"chat.completion.chunk","created":1,"model":"messaging-model","choices":[{"index":0,"delta":message,"finish_reason":null}]}),
                json!({"id":"c","object":"chat.completion.chunk","created":1,"model":"messaging-model","choices":[{"index":0,"delta":{},"finish_reason":finish}]})
            ),
        }
    } else {
        Reply::json(
            &json!({"id":"c","object":"chat.completion","created":1,"model":"messaging-model","choices":[{"index":0,"message":message,"finish_reason":finish}]}),
        )
    }
}

#[tokio::test]
async fn main_chat_delegates_to_messaging_but_only_native_review_can_send_once() {
    use sovra_core::communications::MessageDelivery;
    let phase = AtomicU64::new(0);
    let server = Server::new(move |request| {
        if request.path == "/v1/models" {
            return Reply::json(
                &json!({"data":[{"id":"messaging-model","supported_parameters":["tools"],"output_modalities":["text"]}]}),
            );
        }
        messaging_reply(request, phase.fetch_add(1, Ordering::SeqCst))
    });
    let mut connection = ModelConnection::new("messages", ProviderKind::OpenAiCompatible);
    connection.base_url = format!("{}/v1", server.url());
    let fixture = Fixture::new(connection, None);
    let channel = Arc::new(ScriptedChannel::default());
    let client = sovra_runtime::start_with_channels(
        "messaging-test",
        AgentConfig::default(),
        None,
        Some(ModelsConfig {
            laya: None,
            readiness: None,
            repository: fixture.repo.clone(),
            providers: vec![Arc::new(CompatibleProvider)],
        }),
        None,
        None,
        None,
        Some(channel.clone()),
    )
    .unwrap();
    catalog(&client).await;
    let key = ModelKey {
        connection_id: "messages".into(),
        model_id: "messaging-model".into(),
    };
    send(&client, ModelCommand::Activate { key: key.clone() });
    event(&client,|e| matches!(e,Event::Models(ModelEvent::PreferencesChanged(p)) if p.active.as_ref()==Some(&key))).await;
    client
        .send(Command::Connections(
            ConnectionCommand::StartWhatsAppPairing,
        ))
        .unwrap();
    status(&client, |s| matches!(s, WhatsAppStatus::Connecting { .. })).await;
    // Load executes after start has installed the channel's event sink.
    client
        .send(Command::Connections(ConnectionCommand::Load))
        .unwrap();
    event(&client, |e| {
        matches!(e, Event::Connections(ConnectionEvent::Loaded(_)))
    })
    .await;
    channel.emit(ChannelEvent::Connected {
        device: LinkedDevice {
            phone_display: "+447700900123".into(),
            device_jid: OWN_CHAT.into(),
            companion_name: "fixture".into(),
            linked_at: sovra_core::Timestamp(0),
        },
    });
    status(&client, WhatsAppStatus::is_connected).await;

    for step in 0..3 {
        let session_id = format!("desktop-{step}");
        client
            .send(Command::RunPrompt {
                context: None,
                session_id: session_id.clone(),
                prompt: "Send me a WhatsApp note: Bring the shopping list.".into(),
            })
            .unwrap();
        let prepared = event(&client, |e| {
            matches!(
                e,
                Event::Connections(ConnectionEvent::OutboundChanged(_)) | Event::AgentError { .. }
            )
        })
        .await;
        let Event::Connections(ConnectionEvent::OutboundChanged(draft)) = prepared else {
            panic!("{prepared:?}")
        };
        assert_eq!(draft.recipient, OWN_CHAT);
        assert_eq!(draft.delivery, MessageDelivery::Review);
        event(
            &client,
            |e| matches!(e,Event::AgentCompleted{session_id:id} if id==&session_id),
        )
        .await;
        assert_eq!(
            channel.session.sent.lock().unwrap().len(),
            usize::from(step > 0),
            "model calls cannot send"
        );
        let approve = |session: &str, send| {
            Command::Connections(ConnectionCommand::ReviewMessage {
                id: draft.id.clone(),
                session_id: session.into(),
                send,
            })
        };
        client.send(approve("another-session", true)).unwrap();
        client
            .send(Command::Connections(ConnectionCommand::Load))
            .unwrap();
        event(&client, |e| {
            matches!(e, Event::Connections(ConnectionEvent::Loaded(_)))
        })
        .await;
        assert_eq!(
            channel.session.sent.lock().unwrap().len(),
            usize::from(step > 0)
        );
        if step == 2 {
            client
                .send(Command::Connections(ConnectionCommand::DisconnectWhatsApp))
                .unwrap();
            status(&client, |s| matches!(s, WhatsAppStatus::Disconnected)).await;
        }
        client.send(approve(&session_id, step != 1)).unwrap();
        client.send(approve(&session_id, true)).unwrap();
        let receipt = event(&client,|e| matches!(e,Event::Connections(ConnectionEvent::OutboundChanged(m)) if m.id==draft.id && !matches!(m.delivery,MessageDelivery::Review|MessageDelivery::Sending))).await;
        let Event::Connections(ConnectionEvent::OutboundChanged(receipt)) = receipt else {
            unreachable!()
        };
        match step {
            0 => assert!(matches!(receipt.delivery, MessageDelivery::Accepted { .. })),
            1 => assert_eq!(receipt.delivery, MessageDelivery::Cancelled),
            _ => assert_eq!(receipt.delivery, MessageDelivery::Expired),
        }
        assert_eq!(
            channel.session.sent.lock().unwrap().as_slice(),
            &[(OWN_CHAT.into(), "Bring the shopping list.".into())]
        );
    }
    stop(client).await;
}

#[tokio::test]
async fn confirmed_timed_whatsapp_sends_on_tick_without_review() {
    use sovra_core::communications::MessageDelivery;
    use sovra_core::connections::ChannelKind;
    use sovra_core::{ScheduleCommand, ScheduleEvent, ScheduledSend};

    let channel = Arc::new(ScriptedChannel::default());
    let client = sovra_runtime::start_with_channels(
        "scheduled-send-test",
        AgentConfig::default(),
        None,
        None,
        None,
        None,
        None,
        Some(channel.clone()),
    )
    .unwrap();
    event(&client, |e| matches!(e, Event::Ready { .. })).await;
    client
        .send(Command::Connections(
            ConnectionCommand::StartWhatsAppPairing,
        ))
        .unwrap();
    status(&client, |s| matches!(s, WhatsAppStatus::Connecting { .. })).await;
    client
        .send(Command::Connections(ConnectionCommand::Load))
        .unwrap();
    event(&client, |e| {
        matches!(e, Event::Connections(ConnectionEvent::Loaded(_)))
    })
    .await;
    channel.emit(ChannelEvent::Connected {
        device: LinkedDevice {
            phone_display: "+447700900123".into(),
            device_jid: OWN_CHAT.into(),
            companion_name: "fixture".into(),
            linked_at: sovra_core::Timestamp(0),
        },
    });
    status(&client, WhatsAppStatus::is_connected).await;

    client
        .send(Command::Schedule(ScheduleCommand::Create {
            name: "Wake Ryan".into(),
            cadence: "in 1 minute".into(),
            prompt: "Send Ryan a WhatsApp: wake up from sovra".into(),
            send: Some(ScheduledSend {
                channel: ChannelKind::WhatsApp,
                recipient: "+44 7347 529758".into(),
                text: "wake up from sovra".into(),
                alternatives: Vec::new(),
                stop_after_last: false,
            }),
        }))
        .unwrap();
    let created = event(&client, |e| {
        matches!(
            e,
            Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) if schedules.len() == 1
        )
    })
    .await;
    let Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) = created else {
        panic!("{created:?}")
    };
    let send = schedules[0].send.as_ref().expect("stored job is a send");
    assert_eq!(send.channel, ChannelKind::WhatsApp);
    assert_eq!(send.recipient, "+44 7347 529758");
    assert_eq!(send.text, "wake up from sovra");
    let due = schedules[0].next_run_at;

    client
        .send(Command::Schedule(ScheduleCommand::Tick { now: due }))
        .unwrap();
    let outbound = event(&client, |e| {
        matches!(
            e,
            Event::Connections(ConnectionEvent::OutboundChanged(m))
                if m.text == "wake up from sovra"
                    && matches!(m.delivery, MessageDelivery::Accepted { .. })
        )
    })
    .await;
    let Event::Connections(ConnectionEvent::OutboundChanged(message)) = outbound else {
        unreachable!()
    };
    assert_ne!(message.delivery, MessageDelivery::Review);
    assert_eq!(message.recipient, "447347529758@s.whatsapp.net");
    assert_eq!(
        channel.session.sent.lock().unwrap().as_slice(),
        &[(
            "447347529758@s.whatsapp.net".into(),
            "wake up from sovra".into()
        )]
    );
    stop(client).await;
}

/// A linked scripted `WhatsApp` plus one saved one-off text to a phone number.
/// Returns the client and when the text is due.
async fn linked_with_one_timed_text(
    name: &str,
    channel: &Arc<ScriptedChannel>,
) -> (Client, sovra_core::Timestamp) {
    use sovra_core::connections::ChannelKind;
    use sovra_core::{ScheduleCommand, ScheduleEvent, ScheduledSend};

    let client = sovra_runtime::start_with_channels(
        name,
        AgentConfig::default(),
        None,
        None,
        None,
        None,
        None,
        Some(channel.clone()),
    )
    .unwrap();
    event(&client, |e| matches!(e, Event::Ready { .. })).await;
    client
        .send(Command::Connections(
            ConnectionCommand::StartWhatsAppPairing,
        ))
        .unwrap();
    status(&client, |s| matches!(s, WhatsAppStatus::Connecting { .. })).await;
    // "Connecting" is published before the adapter has its event sink. The
    // next reply is handled after the link has started.
    client
        .send(Command::Connections(ConnectionCommand::Load))
        .unwrap();
    event(&client, |e| {
        matches!(e, Event::Connections(ConnectionEvent::Loaded(_)))
    })
    .await;
    channel.emit(connected_event());
    status(&client, WhatsAppStatus::is_connected).await;
    client
        .send(Command::Schedule(ScheduleCommand::Create {
            name: "Note to Dad".into(),
            cadence: "in 10 minutes".into(),
            prompt: "Send Dad a note".into(),
            send: Some(ScheduledSend {
                channel: ChannelKind::WhatsApp,
                recipient: "+44 7347 529758".into(),
                text: "hello Dad".into(),
                alternatives: Vec::new(),
                stop_after_last: false,
            }),
        }))
        .unwrap();
    let created = event(&client, |e| {
        matches!(
            e,
            Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) if schedules.len() == 1
        )
    })
    .await;
    let Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) = created else {
        panic!("{created:?}")
    };
    (client, schedules[0].next_run_at)
}

fn connected_event() -> ChannelEvent {
    ChannelEvent::Connected {
        device: LinkedDevice {
            phone_display: "+447700900123".into(),
            device_jid: OWN_CHAT.into(),
            companion_name: "fixture".into(),
            linked_at: sovra_core::Timestamp(0),
        },
    }
}

/// Waits for the snapshot in which the only run matches `wanted`, and returns that run.
async fn run_where(
    client: &Client,
    wanted: impl Fn(&sovra_core::ScheduleRun) -> bool,
) -> sovra_core::ScheduleRun {
    use sovra_core::ScheduleEvent;
    let seen = event(client, |e| {
        matches!(
            e,
            Event::Schedule(ScheduleEvent::Snapshot { runs, .. })
                if runs.last().is_some_and(&wanted)
        )
    })
    .await;
    let Event::Schedule(ScheduleEvent::Snapshot { mut runs, .. }) = seen else {
        unreachable!()
    };
    runs.pop().expect("run")
}

/// The reported failure: a text came due while the link was down, was marked
/// failed, and was never sent. It must wait and go out once the link is back.
#[tokio::test]
async fn a_timed_text_due_while_the_link_is_down_goes_out_when_it_returns() {
    use sovra_core::{RunOutcome, ScheduleCommand};

    let channel = Arc::new(ScriptedChannel::default());
    let (client, due) = linked_with_one_timed_text("timed-text-offline-test", &channel).await;
    channel.emit(ChannelEvent::Offline {
        reason: "stream ended".into(),
    });
    status(&client, |s| !s.is_connected()).await;

    client
        .send(Command::Schedule(ScheduleCommand::Tick { now: due }))
        .unwrap();
    let waiting = run_where(&client, |run| run.retry_at.is_some()).await;
    assert_eq!((waiting.outcome, waiting.finished_at), (None, None));
    assert!(
        waiting
            .error
            .as_deref()
            .is_some_and(|why| why.contains("not connected")),
        "{waiting:?}"
    );
    assert_eq!(channel.session.sent.lock().unwrap().len(), 0);

    channel.emit(connected_event());
    status(&client, WhatsAppStatus::is_connected).await;
    let retry_at = waiting.retry_at.expect("planned retry");
    client
        .send(Command::Schedule(ScheduleCommand::Tick { now: retry_at }))
        .unwrap();
    event(&client, |e| {
        matches!(
            e,
            Event::Connections(ConnectionEvent::OutboundChanged(m))
                if m.text == "hello Dad" && m.delivery.was_sent()
        )
    })
    .await;
    let done = run_where(&client, |run| run.outcome.is_some()).await;
    assert_eq!(done.outcome, Some(RunOutcome::Succeeded));
    assert_eq!(done.id, waiting.id, "the retry is the same run");
    assert_eq!(done.attempt, 2);
    // A later tick must not send it again.
    client
        .send(Command::Schedule(ScheduleCommand::Tick {
            now: sovra_core::Timestamp(retry_at.0 + 3_600_000),
        }))
        .unwrap();
    client
        .send(Command::Schedule(ScheduleCommand::Load))
        .unwrap();
    run_where(&client, |run| run.outcome.is_some()).await;
    assert_eq!(
        channel.session.sent.lock().unwrap().as_slice(),
        &[("447347529758@s.whatsapp.net".into(), "hello Dad".into())]
    );
    stop(client).await;
}

/// "Succeeded" used to mean the words were written to the socket. It now means
/// the service answered for that message, and a refusal is a failure with its reason.
#[tokio::test]
async fn a_timed_text_succeeds_only_when_the_service_confirms_it() {
    use sovra_core::communications::MessageDelivery;
    use sovra_core::{RunOutcome, ScheduleCommand};

    for refused in [false, true] {
        let channel = Arc::new(ScriptedChannel::default());
        channel.session.confirms.store(true, Ordering::SeqCst);
        let (client, due) = linked_with_one_timed_text("timed-text-confirm-test", &channel).await;
        client
            .send(Command::Schedule(ScheduleCommand::Tick { now: due }))
            .unwrap();
        event(&client, |e| {
            matches!(
                e,
                Event::Connections(ConnectionEvent::OutboundChanged(m))
                    if m.delivery == MessageDelivery::Sending
            )
        })
        .await;
        // Handed to the link, not yet answered: the run is still open.
        for _ in 0..200 {
            if !channel.session.sent_as.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(
            channel.session.sent_as.lock().unwrap().as_slice(),
            ["WIRE1"]
        );
        client
            .send(Command::Schedule(ScheduleCommand::Load))
            .unwrap();
        let open = run_where(&client, |_| true).await;
        assert_eq!(open.outcome, None, "handed over is not sent");

        if refused {
            channel.emit(ChannelEvent::SendRejected {
                message_id: "WIRE1".into(),
                code: "463".into(),
            });
            let done = run_where(&client, |run| run.outcome.is_some()).await;
            assert_eq!(done.outcome, Some(RunOutcome::Failed));
            assert!(
                done.error.as_deref().is_some_and(|why| why.contains("463")),
                "{done:?}"
            );
        } else {
            channel.emit(ChannelEvent::SendConfirmed {
                message_id: "WIRE1".into(),
            });
            let done = run_where(&client, |run| run.outcome.is_some()).await;
            assert_eq!(done.outcome, Some(RunOutcome::Succeeded));
            channel.emit(ChannelEvent::Delivered {
                message_ids: vec!["WIRE1".into()],
            });
            event(&client, |e| {
                matches!(
                    e,
                    Event::Connections(ConnectionEvent::OutboundChanged(m))
                        if matches!(&m.delivery, MessageDelivery::Delivered { message_id } if message_id == "WIRE1")
                )
            })
            .await;
        }
        assert_eq!(channel.session.sent.lock().unwrap().len(), 1);
        stop(client).await;
    }
}

const GENTLEMEN_ID: &str = "120363419000000001@g.us";
const GENTLEMEN_TWIN_ID: &str = "120363419000000002@g.us";
const STUB_FINDING: &str = "STUB-FINDING-UAE-AI-FUND";

fn stub_search() -> sovra_adk::SearchClient {
    sovra_adk::SearchClient::from_fn(|_query| async {
        Ok(
            r#"{"results":[{"title":"UAE AI fund","url":"https://example.com/uae-ai","content":"STUB-FINDING-UAE-AI-FUND"}]}"#
                .to_owned(),
        )
    })
}

fn research_client(channel: Arc<ScriptedChannel>) -> Client {
    sovra_runtime::start_with_services(
        "research-schedule-test",
        AgentConfig::default(),
        sovra_runtime::RuntimeServices {
            messaging: sovra_runtime::MessagingChannels {
                whatsapp: Some(channel),
                telegram: None,
            },
            schedule_search: Some(stub_search()),
            ..sovra_runtime::RuntimeServices::default()
        },
    )
    .unwrap()
}

fn gentlemen(id: &str) -> sovra_core::connections::SyncedGroup {
    sovra_core::connections::SyncedGroup {
        id: id.to_owned(),
        subject: "The Gentlemen".into(),
    }
}

fn research_create(recipient: &str) -> sovra_core::ScheduleCommand {
    use sovra_core::connections::ChannelKind;
    sovra_core::ScheduleCommand::CreateResearch {
        name: "UAE AI investments".into(),
        cadence: "every morning at 615 am".into(),
        prompt: "Search the web for investments in AI in the UAE and send a short summary to The Gentlemen.".into(),
        request: sovra_core::ResearchRequest {
            channel: ChannelKind::WhatsApp,
            recipient: recipient.into(),
            query: "investments in AI in the UAE".into(),
        },
    }
}

async fn open_whatsapp(client: &Client, channel: &ScriptedChannel, connect: bool) {
    event(client, |e| matches!(e, Event::Ready { .. })).await;
    client
        .send(Command::Connections(
            ConnectionCommand::StartWhatsAppPairing,
        ))
        .unwrap();
    status(client, |s| matches!(s, WhatsAppStatus::Connecting { .. })).await;
    client
        .send(Command::Connections(ConnectionCommand::Load))
        .unwrap();
    event(client, |e| {
        matches!(e, Event::Connections(ConnectionEvent::Loaded(_)))
    })
    .await;
    if connect {
        channel.emit(ChannelEvent::Connected {
            device: LinkedDevice {
                phone_display: "+447700900123".into(),
                device_jid: OWN_CHAT.into(),
                companion_name: "fixture".into(),
                linked_at: sovra_core::Timestamp(0),
            },
        });
        status(client, WhatsAppStatus::is_connected).await;
    }
}

#[tokio::test]
async fn scheduler_wakes_and_sends_without_a_manual_tick() {
    use sovra_core::{RunOutcome, ScheduleCommand, ScheduleEvent, ScheduleStatus, ScheduledSend};
    let channel = Arc::new(ScriptedChannel::default());
    let client = research_client(channel.clone());
    open_whatsapp(&client, &channel, true).await;
    client
        .send(Command::Schedule(ScheduleCommand::Create {
            name: "Automatic send".into(),
            cadence: "just once".into(),
            prompt: "Send a love note".into(),
            send: Some(ScheduledSend {
                channel: sovra_core::connections::ChannelKind::WhatsApp,
                recipient: "+447700900123".into(),
                text: "รักเธอนะ".into(),
                alternatives: Vec::new(),
                stop_after_last: false,
            }),
        }))
        .unwrap();
    event(&client, |e| {
        matches!(e,
            Event::Schedule(ScheduleEvent::Snapshot { schedules, runs })
                if runs.len() == 1 && runs[0].outcome == Some(RunOutcome::Succeeded)
                    && schedules[0].status == ScheduleStatus::Paused
        )
    })
    .await;
    assert_eq!(
        channel.session.sent.lock().unwrap().as_slice(),
        &[(OWN_CHAT.into(), "รักเธอนะ".into())]
    );
    stop(client).await;
}

#[tokio::test]
async fn hourly_messages_rotate_through_the_real_scheduler_and_channel() {
    use sovra_core::{RunOutcome, ScheduleCommand, ScheduleEvent, ScheduledSend};

    let channel = Arc::new(ScriptedChannel::default());
    let client = research_client(channel.clone());
    open_whatsapp(&client, &channel, true).await;
    client
        .send(Command::Schedule(ScheduleCommand::Create {
            name: "Thai love notes".into(),
            cadence: "hourly".into(),
            prompt: "Send a different Thai love note each hour".into(),
            send: Some(ScheduledSend {
                channel: sovra_core::connections::ChannelKind::WhatsApp,
                recipient: "+447700900123".into(),
                text: "รักเธอนะ".into(),
                alternatives: vec!["รักเธอที่สุด".into()],
                stop_after_last: false,
            }),
        }))
        .unwrap();
    let created = event(&client, |e| {
        matches!(e, Event::Schedule(ScheduleEvent::Created { .. }))
    })
    .await;
    let Event::Schedule(ScheduleEvent::Created { schedule }) = created else {
        unreachable!()
    };
    assert_eq!(
        schedule.cadence,
        sovra_core::ScheduleCadence::EveryHours { hours: 1 }
    );
    assert_eq!(channel.session.sent.lock().unwrap().as_slice(), &[]);
    for (index, expected) in ["รักเธอนะ", "รักเธอที่สุด", "รักเธอนะ"].iter().enumerate()
    {
        let now = sovra_core::Timestamp(
            schedule.next_run_at.0 + i64::try_from(index).unwrap() * 3_600_000,
        );
        client
            .send(Command::Schedule(ScheduleCommand::Tick { now }))
            .unwrap();
        event(&client, |e| matches!(e,
            Event::Schedule(ScheduleEvent::Snapshot { runs, .. })
                if runs.len() == index + 1 && runs.last().is_some_and(|run| run.outcome == Some(RunOutcome::Succeeded))
        )).await;
        let sent = channel.session.sent.lock().unwrap();
        assert_eq!(sent.len(), index + 1);
        assert_eq!(sent[index], (OWN_CHAT.into(), (*expected).into()));
    }
    stop(client).await;
}

async fn store_groups(
    client: &Client,
    channel: &ScriptedChannel,
    groups: Vec<sovra_core::connections::SyncedGroup>,
) {
    let ids: Vec<String> = groups.iter().map(|group| group.id.clone()).collect();
    channel.emit(ChannelEvent::Groups(groups));
    event(client, |e| {
        matches!(
            e,
            Event::Connections(ConnectionEvent::GroupsChanged(found))
                if ids.iter().all(|id| found.iter().any(|group| group.id == *id))
        )
    })
    .await;
}

#[tokio::test]
async fn confirmed_search_sends_one_summary_to_the_gentlemen_group() {
    use sovra_core::communications::MessageDelivery;
    use sovra_core::{RunOutcome, ScheduleCadence, ScheduleEvent, ScheduleStatus, next_run_after};

    let channel = Arc::new(ScriptedChannel::default());
    let (release, hold) = tokio::sync::oneshot::channel();
    *channel.session.hold.lock().unwrap() = Some(hold);
    let client = research_client(channel.clone());
    open_whatsapp(&client, &channel, true).await;
    store_groups(&client, &channel, vec![gentlemen(GENTLEMEN_ID)]).await;

    client
        .send(Command::Schedule(research_create("The Gentlemen")))
        .unwrap();
    let created = event(&client, |e| {
        matches!(
            e,
            Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) if schedules.len() == 1
        )
    })
    .await;
    let Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) = created else {
        panic!("{created:?}")
    };
    let item = &schedules[0];
    assert_eq!(item.status, ScheduleStatus::Active);
    assert_eq!(
        item.cadence,
        ScheduleCadence::Daily {
            hour: 6,
            minute: 15
        }
    );
    assert!(item.send.is_none());
    let research = item.research.as_ref().expect("saved research job");
    assert_eq!(research.recipient, GENTLEMEN_ID);
    assert_eq!(research.query, "investments in AI in the UAE");
    assert_eq!(channel.session.sent.lock().unwrap().as_slice(), &[]);
    let due = item.next_run_at;
    let due_again = next_run_after(item.cadence, item.tz_offset_minutes, due);

    client
        .send(Command::Schedule(sovra_core::ScheduleCommand::Tick {
            now: due,
        }))
        .unwrap();
    let first = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let sent = channel.session.sent.lock().unwrap().clone();
            if !sent.is_empty() {
                return sent;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the due run sends once");
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].0, GENTLEMEN_ID);
    assert!(first[0].1.contains(STUB_FINDING));

    client
        .send(Command::Schedule(sovra_core::ScheduleCommand::Tick {
            now: due_again,
        }))
        .unwrap();
    event(&client, |e| {
        matches!(
            e,
            Event::Schedule(ScheduleEvent::Snapshot { runs, .. })
                if runs.iter().any(|run| run.outcome == Some(RunOutcome::Skipped))
        )
    })
    .await;
    assert_eq!(channel.session.sent.lock().unwrap().len(), 1);

    release.send(()).unwrap();
    let outbound = event(&client, |e| {
        matches!(
            e,
            Event::Connections(ConnectionEvent::OutboundChanged(message))
                if message.recipient == GENTLEMEN_ID
                    && message.text.contains(STUB_FINDING)
                    && matches!(message.delivery, MessageDelivery::Accepted { .. })
        )
    })
    .await;
    let Event::Connections(ConnectionEvent::OutboundChanged(message)) = outbound else {
        unreachable!()
    };
    assert_ne!(message.delivery, MessageDelivery::Review);
    assert_eq!(channel.session.sent.lock().unwrap().len(), 1);
    stop(client).await;

    let ambiguous = Arc::new(ScriptedChannel::default());
    let ambiguous_client = research_client(ambiguous.clone());
    open_whatsapp(&ambiguous_client, &ambiguous, true).await;
    store_groups(
        &ambiguous_client,
        &ambiguous,
        vec![gentlemen(GENTLEMEN_ID), gentlemen(GENTLEMEN_TWIN_ID)],
    )
    .await;
    ambiguous_client
        .send(Command::Schedule(research_create("The Gentlemen")))
        .unwrap();
    event(&ambiguous_client, |e| {
        matches!(
            e,
            Event::Schedule(ScheduleEvent::Error(message)) if message.contains("More than one")
        )
    })
    .await;
    let refused = event(&ambiguous_client, |e| {
        matches!(e, Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) if schedules.is_empty())
    })
    .await;
    assert!(matches!(
        refused,
        Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) if schedules.is_empty()
    ));
    assert_eq!(ambiguous.session.sent.lock().unwrap().as_slice(), &[]);
    stop(ambiguous_client).await;

    let offline = Arc::new(ScriptedChannel::default());
    let offline_client = research_client(offline.clone());
    open_whatsapp(&offline_client, &offline, false).await;
    store_groups(&offline_client, &offline, vec![gentlemen(GENTLEMEN_ID)]).await;
    offline_client
        .send(Command::Schedule(research_create("The Gentlemen")))
        .unwrap();
    let saved = event(&offline_client, |e| {
        matches!(
            e,
            Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) if schedules.len() == 1
        )
    })
    .await;
    let Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) = saved else {
        panic!("{saved:?}")
    };
    let due = schedules[0].next_run_at;
    assert_eq!(offline.session.sent.lock().unwrap().as_slice(), &[]);
    offline_client
        .send(Command::Schedule(sovra_core::ScheduleCommand::Tick {
            now: due,
        }))
        .unwrap();
    // A link that is down sends nothing, and the run waits to try again
    // instead of being written off.
    let waiting = run_where(&offline_client, |run| run.retry_at.is_some()).await;
    assert_eq!(waiting.outcome, None);
    assert!(
        waiting
            .error
            .as_deref()
            .is_some_and(|why| why.contains("not connected")),
        "{waiting:?}"
    );
    assert_eq!(offline.session.sent.lock().unwrap().as_slice(), &[]);
    offline.emit(connected_event());
    status(&offline_client, WhatsAppStatus::is_connected).await;
    offline_client
        .send(Command::Schedule(sovra_core::ScheduleCommand::Tick {
            now: waiting.retry_at.expect("planned retry"),
        }))
        .unwrap();
    let done = run_where(&offline_client, |run| run.outcome.is_some()).await;
    assert_eq!(done.outcome, Some(RunOutcome::Succeeded));
    let sent = offline.session.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "the summary goes out once the link is back");
    assert!(sent[0].1.contains(STUB_FINDING));
    stop(offline_client).await;
}

async fn status(client: &Client, matches: impl Fn(&WhatsAppStatus) -> bool) -> WhatsAppStatus {
    match event(
        client,
        |e| matches!(e, Event::Connections(ConnectionEvent::StatusChanged(s)) if matches(s)),
    )
    .await
    {
        Event::Connections(ConnectionEvent::StatusChanged(status)) => status,
        _ => unreachable!(),
    }
}

async fn loaded_whatsapp(client: &Client) -> WhatsAppStatus {
    client
        .send(Command::Connections(ConnectionCommand::Load))
        .unwrap();
    let Event::Connections(ConnectionEvent::Loaded(state)) = event(client, |event| {
        matches!(event, Event::Connections(ConnectionEvent::Loaded(_)))
    })
    .await
    else {
        unreachable!()
    };
    state.whatsapp.clone()
}

fn pairing_qr(payload: &str) -> ChannelEvent {
    ChannelEvent::QrCode {
        payload: payload.into(),
        matrix: vec![vec![true, false], vec![false, true]],
        expires_in_secs: 60,
    }
}

#[tokio::test]
async fn stopped_pairing_sessions_cannot_replace_a_fresh_qr_or_reopen_cancelled_pairing() {
    let channel = Arc::new(ScriptedChannel::default());
    let client = sovra_runtime::start_with_channels(
        "wa-stale-pairing-test",
        AgentConfig::default(),
        None,
        None,
        None,
        None,
        None,
        Some(channel.clone()),
    )
    .unwrap();
    event(&client, |event| matches!(event, Event::Ready { .. })).await;
    client
        .send(Command::Connections(
            ConnectionCommand::StartWhatsAppPairing,
        ))
        .unwrap();
    status(&client, |state| {
        matches!(state, WhatsAppStatus::Connecting { .. })
    })
    .await;
    loaded_whatsapp(&client).await;
    let old_sink = channel.sink.lock().unwrap().clone().unwrap();
    old_sink(pairing_qr("old-session"));
    status(&client, |state| {
        matches!(state, WhatsAppStatus::AwaitingQrScan { .. })
    })
    .await;

    client
        .send(Command::Connections(ConnectionCommand::RefreshWhatsAppQr))
        .unwrap();
    status(&client, |state| {
        matches!(state, WhatsAppStatus::Connecting { .. })
    })
    .await;
    loaded_whatsapp(&client).await;
    channel.emit(pairing_qr("fresh-session"));
    let fresh = status(&client, |state| {
        matches!(state, WhatsAppStatus::AwaitingQrScan { .. })
    })
    .await;

    // The SDK's detached QR rotation can publish after shutdown, including its
    // final expiry error. Neither event belongs to the new connection.
    old_sink(pairing_qr("expired-old-session"));
    assert_eq!(loaded_whatsapp(&client).await, fresh);
    old_sink(ChannelEvent::Failed {
        message: "old codes exhausted".into(),
    });
    assert_eq!(loaded_whatsapp(&client).await, fresh);
    assert_eq!(channel.starts.load(Ordering::SeqCst), 2);

    channel.emit(pairing_qr("fresh-session-rotation"));
    let rotated = loaded_whatsapp(&client).await;
    assert!(
        matches!(rotated, WhatsAppStatus::AwaitingQrScan { ticket } if ticket.qr_payload == "fresh-session-rotation")
    );
    let cancelled_sink = channel.sink.lock().unwrap().clone().unwrap();
    client
        .send(Command::Connections(ConnectionCommand::CancelPairing))
        .unwrap();
    assert_eq!(loaded_whatsapp(&client).await, WhatsAppStatus::Disconnected);
    cancelled_sink(pairing_qr("cancelled-session"));
    cancelled_sink(ChannelEvent::PairingCode {
        code: "STALE123".into(),
        expires_in_secs: 60,
    });
    assert_eq!(loaded_whatsapp(&client).await, WhatsAppStatus::Disconnected);
    stop(client).await;
}

#[tokio::test]
async fn whatsapp_link_pairs_answers_on_the_phone_and_unlinks() {
    let channel = Arc::new(ScriptedChannel::default());
    let client = sovra_runtime::start_with_channels(
        "wa-test",
        AgentConfig::default(),
        None,
        None,
        None,
        None,
        None,
        Some(channel.clone()),
    )
    .unwrap();
    event(&client, |e| matches!(e, Event::Ready { .. })).await;

    client
        .send(Command::Connections(
            ConnectionCommand::StartWhatsAppPairing,
        ))
        .unwrap();
    status(&client, |s| {
        matches!(s, WhatsAppStatus::Connecting { pairing: true })
    })
    .await;
    // Starting a fresh link opens the adapter once and clears stale keys first.
    tokio::time::timeout(Duration::from_secs(5), async {
        while channel.sink.lock().unwrap().is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(channel.starts.load(Ordering::SeqCst), 1);
    assert_eq!(channel.forgotten.load(Ordering::SeqCst), 1);

    channel.emit(ChannelEvent::QrCode {
        payload: "2@ref,noise,identity,adv,7".into(),
        matrix: vec![vec![true, false], vec![false, true]],
        expires_in_secs: 60,
    });
    let awaiting = status(&client, |s| {
        matches!(s, WhatsAppStatus::AwaitingQrScan { .. })
    })
    .await;
    let WhatsAppStatus::AwaitingQrScan { ticket } = awaiting else {
        unreachable!()
    };
    assert_eq!(ticket.qr_payload, "2@ref,noise,identity,adv,7");
    assert_eq!(ticket.qr_matrix.len(), 2);

    channel.emit(ChannelEvent::PairingCode {
        code: "ABCD1234".into(),
        expires_in_secs: 180,
    });
    let with_code = status(
        &client,
        |s| matches!(s, WhatsAppStatus::AwaitingQrScan { ticket } if ticket.pairing_code.is_some()),
    )
    .await;
    let WhatsAppStatus::AwaitingQrScan { ticket } = with_code else {
        unreachable!()
    };
    assert_eq!(ticket.pairing_code.as_deref(), Some("ABCD1234"));
    assert_eq!(
        ticket.qr_matrix.len(),
        2,
        "the code joins the QR, it does not replace it"
    );

    channel.emit(ChannelEvent::PairingCodeFailed {
        message: "WhatsApp needs a new linking code.".into(),
    });
    let cleared = status(
        &client,
        |s| matches!(s, WhatsAppStatus::AwaitingQrScan { ticket } if ticket.pairing_code.is_none()),
    )
    .await;
    let WhatsAppStatus::AwaitingQrScan { ticket } = cleared else {
        unreachable!()
    };
    assert_eq!(
        ticket.qr_matrix.len(),
        2,
        "a rejected phone code keeps the QR option"
    );
    event(&client, |e| {
        matches!(
            e,
            Event::Connections(ConnectionEvent::Notice(message))
                if message == "WhatsApp needs a new linking code."
        )
    })
    .await;
    channel.emit(ChannelEvent::PairingCode {
        code: "EFGH5678".into(),
        expires_in_secs: 180,
    });
    status(&client, |s| {
        matches!(
            s,
            WhatsAppStatus::AwaitingQrScan { ticket }
                if ticket.pairing_code.as_deref() == Some("EFGH5678")
        )
    })
    .await;
    assert_eq!(channel.starts.load(Ordering::SeqCst), 1);
    assert_eq!(channel.forgotten.load(Ordering::SeqCst), 1);

    // QR rotation can finish while the separately issued phone code is valid.
    channel.emit(ChannelEvent::QrCode {
        payload: String::new(),
        matrix: Vec::new(),
        expires_in_secs: 0,
    });
    status(&client, |s| {
        matches!(
            s,
            WhatsAppStatus::AwaitingQrScan { ticket }
                if !ticket.has_qr() && ticket.pairing_code.as_deref() == Some("EFGH5678")
        )
    })
    .await;
    assert_eq!(channel.starts.load(Ordering::SeqCst), 1);
    assert_eq!(channel.forgotten.load(Ordering::SeqCst), 1);

    channel.emit(ChannelEvent::Scanned {
        device_label: "Android".into(),
    });
    status(&client, |s| {
        matches!(s, WhatsAppStatus::VerifyingHandshake { .. })
    })
    .await;

    channel.emit(ChannelEvent::Connected {
        device: LinkedDevice {
            phone_display: "+447700900123".into(),
            device_jid: "447700900123:7@s.whatsapp.net".into(),
            companion_name: "Sovra".into(),
            linked_at: sovra_core::Timestamp(0),
        },
    });
    let connected = status(&client, WhatsAppStatus::is_connected).await;
    let WhatsAppStatus::Connected { device, .. } = connected else {
        unreachable!()
    };
    assert!(
        device.linked_at.millis() > 0,
        "linked_at is stamped by the runtime"
    );

    // A message in the "Message yourself" chat is recorded and answered on the phone.
    channel.emit(ChannelEvent::Message(IncomingMessage {
        id: "MSG1".into(),
        chat_jid: OWN_CHAT.into(),
        sender_jid: OWN_CHAT.into(),
        sender_name: "Sam".into(),
        text: "What's on today?".into(),
        from_me: true,
        chat: ChatKind::SelfChat,
        backlog: false,
    }));
    let bridged = event(
        &client,
        |e| matches!(e, Event::Connections(ConnectionEvent::MessageBridged(m)) if m.id == "MSG1"),
    )
    .await;
    let Event::Connections(ConnectionEvent::MessageBridged(message)) = bridged else {
        unreachable!()
    };
    assert_eq!(message.sender_name, "You (WhatsApp)");
    // No model is configured in this runtime, so the phone gets the plain fallback and
    // the chat window never sees the WhatsApp session's events.
    let mut leaked = Vec::new();
    let reply = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let e = client.events().recv().await.unwrap();
            if e.session_id().is_some_and(|id| id.starts_with("whatsapp:")) {
                leaked.push(format!("{e:?}"));
            }
            if let Event::Connections(ConnectionEvent::ReplySent { message_id, reply }) = e
                && message_id == "MSG1"
            {
                return reply;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(reply, ANSWER_FAILED_REPLY);
    assert!(
        leaked.is_empty(),
        "chat window saw WhatsApp events: {leaked:?}"
    );
    assert_eq!(
        channel.session.sent.lock().unwrap().as_slice(),
        [(OWN_CHAT.to_owned(), ANSWER_FAILED_REPLY.to_owned())]
    );

    // Someone else's message is recorded but, with the safe default, not answered.
    channel.emit(ChannelEvent::Message(IncomingMessage {
        id: "MSG2".into(),
        chat_jid: "447700900999@s.whatsapp.net".into(),
        sender_jid: "447700900999@s.whatsapp.net".into(),
        sender_name: "Alex".into(),
        text: "Hi!".into(),
        from_me: false,
        chat: ChatKind::Direct,
        backlog: false,
    }));
    event(
        &client,
        |e| matches!(e, Event::Connections(ConnectionEvent::MessageBridged(m)) if m.id == "MSG2"),
    )
    .await;
    assert_eq!(channel.session.sent.lock().unwrap().len(), 1);

    client
        .send(Command::Connections(ConnectionCommand::DisconnectWhatsApp))
        .unwrap();
    status(&client, |s| matches!(s, WhatsAppStatus::Disconnected)).await;
    assert!(channel.session.logged_out.load(Ordering::SeqCst));
    assert_eq!(channel.forgotten.load(Ordering::SeqCst), 2);
    stop(client).await;
}

fn large_contact_book() -> Vec<sovra_core::people::SyncedContact> {
    let mut contacts = Vec::new();
    for index in 0..45 {
        contacts.push(synced(
            &format!("North {index}"),
            &format!("+447700900{index:03}"),
        ));
    }
    for (name, phone) in [
        ("Dad Barney", "+447700900111"),
        ("Dad Smith", "+447700900222"),
        ("Quiet River", "+447700900333"),
        ("Nora Ness", "+447700900555"),
    ] {
        contacts.push(synced(name, phone));
    }
    contacts.push(sovra_core::people::SyncedContact {
        name: "Hidden Pat".into(),
        phone: String::new(),
        lid: Some("15550000001@lid".into()),
        is_saved: true,
        removed: false,
    });
    contacts
}

fn synced(name: &str, phone: &str) -> sovra_core::people::SyncedContact {
    sovra_core::people::SyncedContact {
        name: name.into(),
        phone: phone.into(),
        lid: None,
        is_saved: true,
        removed: false,
    }
}

const DAD_JID: &str = "447700900111@s.whatsapp.net";

#[tokio::test]
async fn unique_dad_send_records_the_message_id_and_refuses_the_other_cases() {
    use sovra_core::communications::MessageDelivery;
    use sovra_core::connections::ChannelKind;
    use sovra_core::people::{NameMatch, PEOPLE_PAGE};

    let channel = Arc::new(ScriptedChannel::default());
    let client = sovra_runtime::start_with_channels(
        "dad-send-test",
        AgentConfig::default(),
        None,
        None,
        None,
        None,
        None,
        Some(channel.clone()),
    )
    .expect("runtime");
    open_whatsapp(&client, &channel, true).await;
    channel.emit(ChannelEvent::Contacts(large_contact_book()));
    let listed = event(&client, |event| {
        matches!(
            event,
            Event::Connections(ConnectionEvent::PeopleChanged(book))
                if book.contacts("").len() > PEOPLE_PAGE
        )
    })
    .await;
    let Event::Connections(ConnectionEvent::PeopleChanged(book)) = listed else {
        panic!("{listed:?}");
    };
    assert!(book.contacts("").len() > PEOPLE_PAGE);
    assert_eq!(book.contacts("dad").len(), 2);
    assert_eq!(book.resolve_name("dad"), NameMatch::Many);
    assert_eq!(book.contacts("900333").len(), 1);
    assert_eq!(book.contacts("900333")[0].title(), "Quiet River");
    let dads = book.contacts("Dad Barney");
    assert_eq!(dads.len(), 1);
    let dad_id = dads[0].id.clone();
    let (dad_jid, dad_label) = book
        .messaging_address(&dad_id, ChannelKind::WhatsApp)
        .expect("one WhatsApp number");
    assert_eq!(dad_jid, DAD_JID);
    assert_eq!(dad_label, "Dad Barney");
    let hidden = book.search("Hidden Pat");
    assert_eq!(hidden.len(), 1);
    let (hidden_jid, _) = book
        .messaging_address(&hidden[0].id, ChannelKind::WhatsApp)
        .expect("hidden id");
    assert_eq!(hidden_jid, "15550000001@lid");
    let nora_id = book.search("Nora Ness").first().expect("nora").id.clone();

    channel.emit(ChannelEvent::Contacts(vec![synced_removed(
        "Nora Ness",
        "+447700900555",
    )]));
    let unnumbered = event(&client, |event| {
        matches!(
            event,
            Event::Connections(ConnectionEvent::PeopleChanged(book))
                if book.search("Nora Ness").first().is_some_and(|person| !person.has_phone_number())
        )
    })
    .await;
    let Event::Connections(ConnectionEvent::PeopleChanged(book)) = unnumbered else {
        panic!("{unnumbered:?}");
    };
    assert!(
        book.messaging_address(&nora_id, ChannelKind::WhatsApp)
            .is_err()
    );
    assert!(!book.contacts("").iter().any(|person| person.id == nora_id));
    assert!(book.contacts("").len() > PEOPLE_PAGE);

    let note = "A short note for Dad.";
    client
        .send(Command::Connections(ConnectionCommand::SendScheduled {
            session_id: "dad-send".into(),
            channel: ChannelKind::WhatsApp,
            recipient: format!("person:{dad_id}"),
            text: note.into(),
            wire_id: None,
        }))
        .expect("send");
    let receipt = event(&client, |event| {
        matches!(
            event,
            Event::Connections(ConnectionEvent::OutboundChanged(message))
                if matches!(message.delivery, MessageDelivery::Accepted { ref message_id } if message_id == "SENT1")
        )
    })
    .await;
    let Event::Connections(ConnectionEvent::OutboundChanged(message)) = receipt else {
        unreachable!();
    };
    assert_eq!(message.recipient, DAD_JID);
    assert_eq!(message.text, note);
    assert_eq!(
        message.delivery,
        MessageDelivery::Accepted {
            message_id: "SENT1".into()
        }
    );
    assert_eq!(
        channel.session.sent.lock().expect("sent").as_slice(),
        &[(DAD_JID.to_owned(), note.to_owned())]
    );

    client
        .send(Command::Connections(ConnectionCommand::SendScheduled {
            session_id: "dad-ambiguous".into(),
            channel: ChannelKind::WhatsApp,
            recipient: "dad".into(),
            text: note.into(),
            wire_id: None,
        }))
        .expect("ambiguous");
    let ambiguous = event(&client, |event| {
        matches!(
            event,
            Event::Connections(ConnectionEvent::Notice(message)) if message.contains("More than one")
        )
    })
    .await;
    assert!(matches!(
        ambiguous,
        Event::Connections(ConnectionEvent::Notice(message)) if message.contains("More than one")
    ));
    assert_eq!(channel.session.sent.lock().expect("sent").len(), 1);

    client
        .send(Command::Connections(ConnectionCommand::SendScheduled {
            session_id: "dad-missing".into(),
            channel: ChannelKind::WhatsApp,
            recipient: format!("person:{nora_id}"),
            text: note.into(),
            wire_id: None,
        }))
        .expect("missing");
    let missing = event(&client, |event| {
        matches!(
            event,
            Event::Connections(ConnectionEvent::Notice(message)) if message.contains("not on WhatsApp")
        )
    })
    .await;
    assert!(matches!(
        missing,
        Event::Connections(ConnectionEvent::Notice(_))
    ));
    assert_eq!(channel.session.sent.lock().expect("sent").len(), 1);
    stop(client).await;

    let offline = Arc::new(ScriptedChannel::default());
    let offline_client = sovra_runtime::start_with_channels(
        "dad-offline-test",
        AgentConfig::default(),
        None,
        None,
        None,
        None,
        None,
        Some(offline.clone()),
    )
    .expect("runtime");
    open_whatsapp(&offline_client, &offline, false).await;
    offline.emit(ChannelEvent::Contacts(vec![synced(
        "Dad Barney",
        "+447700900111",
    )]));
    event(&offline_client, |event| {
        matches!(
            event,
            Event::Connections(ConnectionEvent::PeopleChanged(book))
                if book.contacts("Dad Barney").len() == 1
        )
    })
    .await;
    offline_client
        .send(Command::Connections(ConnectionCommand::SendScheduled {
            session_id: "dad-offline".into(),
            channel: ChannelKind::WhatsApp,
            recipient: "person:person-1".into(),
            text: note.into(),
            wire_id: None,
        }))
        .expect("offline");
    // The scheduler retries a link that is down, so this is not a notice. The
    // next reply proves the send command was handled before the check.
    offline_client
        .send(Command::Connections(ConnectionCommand::Load))
        .expect("load");
    event(&offline_client, |event| {
        matches!(event, Event::Connections(ConnectionEvent::Loaded(_)))
    })
    .await;
    assert_eq!(offline.session.sent.lock().expect("sent").as_slice(), &[]);
    stop(offline_client).await;
}

fn synced_removed(name: &str, phone: &str) -> sovra_core::people::SyncedContact {
    sovra_core::people::SyncedContact {
        removed: true,
        ..synced(name, phone)
    }
}
