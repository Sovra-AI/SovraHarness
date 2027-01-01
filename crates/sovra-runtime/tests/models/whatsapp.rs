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
    ready: tokio::sync::Notify,
    waiting: tokio::sync::Notify,
    start_gate: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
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
        let gate = self.start_gate.lock().unwrap().take();
        if let Some(gate) = gate {
            gate.await.expect("test releases channel startup");
        }
        *self.sink.lock().unwrap() = Some(events);
        self.ready.notify_one();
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
    async fn wait_started(&self) {
        self.waiting.notify_one();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let ready = self.ready.notified();
                if self.sink.lock().unwrap().is_some() {
                    break;
                }
                ready.await;
            }
        })
        .await
        .expect("scripted channel installed its event callback");
    }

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
            hardware: None,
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
    channel.wait_started().await;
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
    channel.wait_started().await;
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
    // The connecting status precedes the background adapter's event callback.
    channel.wait_started().await;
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
    channel.wait_started().await;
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
async fn whatsapp_fixture_waits_for_the_adapter_before_emitting() {
    let channel = Arc::new(ScriptedChannel::default());
    let (release, gate) = tokio::sync::oneshot::channel();
    *channel.start_gate.lock().unwrap() = Some(gate);
    let client = research_client(channel.clone());
    {
        let opening = open_whatsapp(&client, &channel, true);
        tokio::pin!(opening);
        tokio::select! {
            () = &mut opening => panic!("pairing must wait for the adapter callback"),
            () = channel.waiting.notified() => {}
        }
        assert!(channel.sink.lock().unwrap().is_none());
        release.send(()).expect("release delayed adapter startup");
        opening.await;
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
    let due_again = next_run_after(
        item.cadence,
        &sovra_core::LocalZone::fixed_offset(item.tz_offset_minutes),
        due,
    );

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
    channel.wait_started().await;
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

const DAD_FEATURES: [&str; 6] = [
    "A large inner display folds open.",
    "A cover screen works while the phone is closed.",
    "Apple Intelligence runs on the device.",
    "Cameras sit on both sides.",
    "The battery lasts all day.",
    "The apps you already use still run.",
];
const DAD_JID: &str = "447700900111@s.whatsapp.net";

fn scripted_findings(
    findings: Vec<Option<&'static str>>,
) -> (sovra_adk::SearchClient, Arc<AtomicU64>) {
    let calls = Arc::new(AtomicU64::new(0));
    let queue = Arc::new(Mutex::new(std::collections::VecDeque::from(findings)));
    let calls_for_search = Arc::clone(&calls);
    let client = sovra_adk::SearchClient::from_fn(move |_query| {
        let call = calls_for_search.fetch_add(1, Ordering::SeqCst) + 1;
        let next = queue.lock().expect("findings").pop_front().flatten();
        let body = match next {
            Some(feature) => json!({
                "results": [{
                    "title": "iPhone Duo listing",
                    "url": format!("https://example.com/duo-{call}"),
                    "content": feature,
                }]
            })
            .to_string(),
            None => r#"{"results":[]}"#.to_owned(),
        };
        async move { Ok(body) }
    });
    (client, calls)
}

fn feature_client(channel: Arc<ScriptedChannel>, search: sovra_adk::SearchClient) -> Client {
    sovra_runtime::start_with_services(
        "dad-feature-schedule-test",
        AgentConfig::default(),
        sovra_runtime::RuntimeServices {
            messaging: sovra_runtime::MessagingChannels {
                whatsapp: Some(channel),
                telegram: None,
            },
            schedule_search: Some(search),
            ..sovra_runtime::RuntimeServices::default()
        },
    )
    .expect("runtime")
}

async fn wait_sent(channel: &ScriptedChannel, count: usize) -> Vec<(String, String)> {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let sent = channel.session.sent.lock().expect("sent").clone();
            if sent.len() == count {
                return sent;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the due run sends")
}

async fn wait_runs(client: &Client, succeeded: usize, failed: usize) {
    event(client, |event| {
        let Event::Schedule(sovra_core::ScheduleEvent::Snapshot { runs, .. }) = event else {
            return false;
        };
        let ok = runs
            .iter()
            .filter(|run| run.outcome == Some(sovra_core::RunOutcome::Succeeded))
            .count();
        let bad = runs
            .iter()
            .filter(|run| run.outcome == Some(sovra_core::RunOutcome::Failed))
            .count();
        ok == succeeded && bad == failed
    })
    .await;
}

#[tokio::test]
async fn dad_hour_dispatches_six_features_and_skips_empty_or_repeat() {
    use sovra_core::connections::ChannelKind;
    use sovra_core::people::SyncedContact;
    use sovra_core::{ResearchRequest, ScheduleCommand, ScheduleEvent, ScheduleStatus};

    let mut script: Vec<Option<&str>> = DAD_FEATURES.iter().copied().map(Some).collect();
    script.push(Some(DAD_FEATURES[0]));
    script.push(Some(DAD_FEATURES[0]));
    script.push(None);
    let (search, calls) = scripted_findings(script);
    let channel = Arc::new(ScriptedChannel::default());
    let client = feature_client(Arc::clone(&channel), search);
    open_whatsapp(&client, &channel, true).await;
    channel.emit(ChannelEvent::Contacts(vec![SyncedContact {
        name: "Dad".into(),
        phone: "+447700900111".into(),
        removed: false,
    }]));
    event(&client, |event| {
        matches!(
            event,
            Event::Connections(ConnectionEvent::PeopleChanged(book))
                if book.people.iter().any(|person| person.title() == "Dad")
        )
    })
    .await;

    client
        .send(Command::Schedule(ScheduleCommand::CreateResearch {
            name: "Text Dad".into(),
            cadence: "every 10 minutes for 1 hour".into(),
            prompt: "Look up one new iPhone Duo feature and text Dad".into(),
            request: ResearchRequest {
                channel: ChannelKind::WhatsApp,
                recipient: "my dad".into(),
                query: "iPhone Duo features".into(),
            },
        }))
        .expect("create");
    let created = event(&client, |event| {
        matches!(
            event,
            Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) if schedules.len() == 1
        )
    })
    .await;
    let Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) = created else {
        panic!("{created:?}");
    };
    let item = &schedules[0];
    assert_eq!(item.status, ScheduleStatus::Active);
    assert!(item.send.is_none(), "the message body is not frozen");
    let research = item.research.as_ref().expect("lookup job");
    assert_eq!(research.recipient, "person:person-1");
    assert_eq!(research.query, "iPhone Duo features");
    assert_eq!(research.sent.len(), 0);
    let start = item.created_at;
    assert_eq!(item.next_run_at, start);

    for (step, feature) in DAD_FEATURES.iter().enumerate() {
        client
            .send(Command::Schedule(ScheduleCommand::Tick {
                now: sovra_core::Timestamp(
                    start.0 + i64::try_from(step).expect("slot") * 10 * 60_000,
                ),
            }))
            .expect("tick");
        let sent = wait_sent(&channel, step + 1).await;
        assert_eq!(sent[step].0, DAD_JID);
        assert_eq!(sent[step].1, *feature);
        wait_runs(&client, step + 1, 0).await;
    }
    assert_eq!(calls.load(Ordering::SeqCst), 6);
    client
        .send(Command::Schedule(ScheduleCommand::Tick {
            now: sovra_core::Timestamp(start.0 + 3_600_000),
        }))
        .expect("hour tick");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(channel.session.sent.lock().expect("sent").len(), 6);
    assert_eq!(calls.load(Ordering::SeqCst), 6);

    client
        .send(Command::Schedule(ScheduleCommand::CreateResearch {
            name: "Text Dad again".into(),
            cadence: "every 10 minutes for 1 hour".into(),
            prompt: "Look up one new iPhone Duo feature and text Dad".into(),
            request: ResearchRequest {
                channel: ChannelKind::WhatsApp,
                recipient: "dad".into(),
                query: "iPhone Duo features".into(),
            },
        }))
        .expect("second job");
    let second = event(&client, |event| {
        matches!(
            event,
            Event::Schedule(ScheduleEvent::Snapshot { schedules, .. })
                if schedules.iter().any(|item| item.name == "Text Dad again")
        )
    })
    .await;
    let Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) = second else {
        panic!("{second:?}");
    };
    let again = schedules
        .iter()
        .find(|item| item.name == "Text Dad again")
        .expect("second job");
    assert_eq!(
        again.research.as_ref().expect("lookup").recipient,
        "person:person-1"
    );
    let again_at = again.created_at;

    client
        .send(Command::Schedule(ScheduleCommand::Tick { now: again_at }))
        .expect("first of the second job");
    let sent = wait_sent(&channel, 7).await;
    assert_eq!(sent[6].0, DAD_JID);
    assert_eq!(sent[6].1, DAD_FEATURES[0]);
    wait_runs(&client, 7, 0).await;

    client
        .send(Command::Schedule(ScheduleCommand::Tick {
            now: sovra_core::Timestamp(again_at.0 + 10 * 60_000),
        }))
        .expect("repeat");
    wait_runs(&client, 7, 1).await;
    assert_eq!(channel.session.sent.lock().expect("sent").len(), 7);

    client
        .send(Command::Schedule(ScheduleCommand::Tick {
            now: sovra_core::Timestamp(again_at.0 + 20 * 60_000),
        }))
        .expect("empty");
    wait_runs(&client, 7, 2).await;
    assert_eq!(channel.session.sent.lock().expect("sent").len(), 7);
    assert_eq!(calls.load(Ordering::SeqCst), 9);
    let texts: Vec<String> = channel
        .session
        .sent
        .lock()
        .expect("sent")
        .iter()
        .map(|(_, text)| text.clone())
        .collect();
    assert_eq!(texts[..6], DAD_FEATURES.map(String::from));
    assert_eq!(texts[6], DAD_FEATURES[0]);
    stop(client).await;
}

/// The whole way from the switch in Settings to the message: with Web search
/// off a research task asks no search service and sends nothing, and it goes
/// out once when the switch comes back.
#[tokio::test]
async fn scheduled_research_follows_the_web_search_switch() {
    use sovra_core::{RunOutcome, ScheduleCommand, ScheduleEvent};

    let web_search = |on: bool| ModelCommand::SetAgentSettings {
        settings: AgentSettings {
            web_search_enabled: on,
            ..Default::default()
        },
    };
    let connection = ModelConnection::new("unused", ProviderKind::Ollama);
    let fixture = Fixture::new(connection, None);
    let (search, calls) = scripted_findings(DAD_FEATURES.iter().copied().map(Some).collect());
    let channel = Arc::new(ScriptedChannel::default());
    let client = sovra_runtime::start_with_services(
        "research-switch-test",
        AgentConfig::default(),
        sovra_runtime::RuntimeServices {
            models: Some(ModelsConfig {
                laya: None,
                hardware: None,
                readiness: None,
                repository: fixture.repo.clone(),
                providers: Vec::new(),
            }),
            messaging: sovra_runtime::MessagingChannels {
                whatsapp: Some(channel.clone()),
                telegram: None,
            },
            schedule_search: Some(search),
            ..sovra_runtime::RuntimeServices::default()
        },
    )
    .expect("runtime");
    open_whatsapp(&client, &channel, true).await;
    store_groups(&client, &channel, vec![gentlemen(GENTLEMEN_ID)]).await;
    send(&client, web_search(false));
    event(&client, |event| {
        matches!(
            event,
            Event::Models(ModelEvent::PreferencesChanged(preferences))
                if !preferences.agent_settings.web_search_enabled
        )
    })
    .await;

    // Due the moment it is saved.
    client
        .send(Command::Schedule(ScheduleCommand::CreateResearch {
            name: "Duo news".into(),
            cadence: "every 10 minutes for 1 hour".into(),
            prompt: "Look up iPhone Duo features for the group".into(),
            request: sovra_core::ResearchRequest {
                channel: sovra_core::connections::ChannelKind::WhatsApp,
                recipient: GENTLEMEN_ID.into(),
                query: "iPhone Duo features".into(),
            },
        }))
        .expect("create");
    let created = event(&client, |event| {
        matches!(event, Event::Schedule(ScheduleEvent::Created { .. }))
    })
    .await;
    let Event::Schedule(ScheduleEvent::Created { schedule }) = created else {
        panic!("{created:?}");
    };
    client
        .send(Command::Schedule(ScheduleCommand::Tick {
            now: schedule.created_at,
        }))
        .expect("tick");
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "no search service is asked"
    );
    assert!(channel.session.sent.lock().expect("sent").is_empty());

    send(&client, web_search(true));
    let sent = wait_sent(&channel, 1).await;
    assert_eq!(sent[0].0, GENTLEMEN_ID);
    let runs = event(&client, |event| {
        matches!(
            event,
            Event::Schedule(ScheduleEvent::Snapshot { runs, .. })
                if runs.iter().any(|run| run.outcome.is_some())
        )
    })
    .await;
    let Event::Schedule(ScheduleEvent::Snapshot { runs, .. }) = runs else {
        panic!("{runs:?}");
    };
    assert_eq!(runs.len(), 1, "the waiting left no failed run: {runs:?}");
    assert_eq!(runs[0].outcome, Some(RunOutcome::Succeeded));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(channel.session.sent.lock().expect("sent").len(), 1);
    stop(client).await;
}
