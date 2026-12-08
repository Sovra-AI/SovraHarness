//! A messaging link that is slow to open, or whose session ends by itself,
//! through the real `Client` with a scripted adapter: opening never stops the
//! rest of Connections from answering, a failure that needs the person waits
//! for them, and Reconnect brings a linked account back without linking again.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sovra_core::connections::{
    ChannelError, ChannelEvent, ChannelKind, ChannelSession, ChannelSink, ChannelStartOptions,
    ConnectionCommand, ConnectionEvent, ConnectionsState, LinkedDevice, MessagingChannel,
    TelegramStatus, WhatsAppStatus,
};
use sovra_core::{AgentConfig, Command, Event, Timestamp};
use sovra_runtime::{Client, MessagingChannels, RuntimeServices};

const TOKEN: &str = "123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw5";

#[derive(Default)]
struct Session {
    stopped: AtomicBool,
}

#[async_trait::async_trait]
impl ChannelSession for Session {
    async fn send_text(&self, _chat_jid: &str, _text: &str) -> Result<String, ChannelError> {
        Ok("sent".into())
    }

    async fn logout(&self) {}

    async fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    fn own_chat_jid(&self) -> Option<String> {
        None
    }
}

/// A link with a saved credential whose `start` can be held open, like a
/// service that is slow to answer.
#[derive(Default)]
struct Link {
    sink: Mutex<Option<ChannelSink>>,
    sessions: Mutex<Vec<Arc<Session>>>,
    starts: AtomicU64,
    forgotten: AtomicU64,
    /// While set, `start` waits here before it returns.
    gate: Mutex<Option<async_channel::Receiver<()>>>,
}

impl Link {
    fn emit(&self, event: ChannelEvent) {
        let sink = self
            .sink
            .lock()
            .expect("lock")
            .clone()
            .expect("link started");
        sink(event);
    }

    fn starts(&self) -> u64 {
        self.starts.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl MessagingChannel for Link {
    async fn start(
        &self,
        _options: ChannelStartOptions,
        events: ChannelSink,
    ) -> Result<Arc<dyn ChannelSession>, ChannelError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        let gate = self.gate.lock().expect("lock").clone();
        if let Some(gate) = gate {
            let _ = gate.recv().await;
        }
        *self.sink.lock().expect("lock") = Some(events);
        let session = Arc::new(Session::default());
        self.sessions.lock().expect("lock").push(session.clone());
        Ok(session)
    }

    fn has_saved_link(&self) -> bool {
        true
    }

    fn forget(&self) -> Result<(), ChannelError> {
        self.forgotten.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn runtime(whatsapp: &Arc<Link>, telegram: &Arc<Link>) -> Client {
    sovra_runtime::start_with_services(
        "link-recovery",
        AgentConfig::default(),
        RuntimeServices {
            messaging: MessagingChannels {
                whatsapp: Some(whatsapp.clone()),
                telegram: Some(telegram.clone()),
            },
            ..RuntimeServices::default()
        },
    )
    .expect("runtime")
}

async fn until(
    client: &Client,
    state: &mut ConnectionsState,
    done: impl Fn(&ConnectionEvent) -> bool,
) {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Event::Connections(event) = client.events().recv().await.expect("event") {
                let matched = done(&event);
                state.apply(&event);
                if matched {
                    return;
                }
            }
        }
    })
    .await
    .expect("the expected connection event arrives");
}

async fn eventually(what: &str, check: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !check() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

fn send(client: &Client, command: ConnectionCommand) {
    client.send(Command::Connections(command)).expect("sent");
}

/// Regression: opening a link was awaited inside the one task that serves all
/// of Connections, so a service slow to answer froze clicks, messages and tools.
#[tokio::test]
async fn a_link_that_is_slow_to_open_does_not_stop_connections_from_answering() {
    let (whatsapp, telegram) = (Arc::new(Link::default()), Arc::new(Link::default()));
    let (release, gate) = async_channel::bounded(1);
    *telegram.gate.lock().expect("lock") = Some(gate);
    let client = runtime(&whatsapp, &telegram);
    let mut state = ConnectionsState::default();

    send(
        &client,
        ConnectionCommand::ConnectTelegram {
            token: TOKEN.into(),
        },
    );
    eventually("the bot starts opening", || telegram.starts() == 1).await;
    // Telegram has not answered, yet the rest still works.
    send(&client, ConnectionCommand::Load);
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if let Event::Connections(ConnectionEvent::Loaded(_)) =
                client.events().recv().await.expect("event")
            {
                return;
            }
        }
    })
    .await
    .expect("Connections answers while a link is still opening");

    // The person gives up before Telegram answers. The session that opens
    // afterwards belongs to nobody: it is closed and its token forgotten again.
    send(&client, ConnectionCommand::DisconnectTelegram);
    until(&client, &mut state, |event| {
        matches!(
            event,
            ConnectionEvent::TelegramStatusChanged(TelegramStatus::Disconnected)
        )
    })
    .await;
    let forgotten = telegram.forgotten.load(Ordering::SeqCst);
    release.send(()).await.expect("released");
    eventually("the late session is closed", || {
        telegram
            .sessions
            .lock()
            .unwrap()
            .first()
            .is_some_and(|session| session.stopped.load(Ordering::SeqCst))
    })
    .await;
    eventually("the token it may have saved is removed", || {
        telegram.forgotten.load(Ordering::SeqCst) > forgotten
    })
    .await;
    assert_eq!(state.telegram, TelegramStatus::Disconnected);
    client.shutdown_blocking().expect("shutdown");
}

fn device() -> LinkedDevice {
    LinkedDevice {
        phone_display: "+44 7700 900123".into(),
        device_jid: "447700900123:7@s.whatsapp.net".into(),
        companion_name: "Sovra".into(),
        linked_at: Timestamp(0),
    }
}

/// Regression: a failure on a linked account closed the session and nothing
/// brought it back short of a restart or a new QR code.
#[tokio::test]
async fn a_failure_that_needs_the_person_waits_and_reconnect_keeps_the_link() {
    let (whatsapp, telegram) = (Arc::new(Link::default()), Arc::new(Link::default()));
    let client = runtime(&whatsapp, &telegram);
    let mut state = ConnectionsState::default();

    send(&client, ConnectionCommand::StartWhatsAppPairing);
    eventually("the link opens", || {
        whatsapp.sink.lock().expect("lock").is_some()
    })
    .await;
    whatsapp.emit(ChannelEvent::Connected { device: device() });
    until(&client, &mut state, |event| {
        matches!(
            event,
            ConnectionEvent::StatusChanged(WhatsAppStatus::Connected { online: true, .. })
        )
    })
    .await;
    let forgotten = whatsapp.forgotten.load(Ordering::SeqCst);

    // Nothing Sovra can wait out: it says so and stops trying by itself.
    whatsapp.emit(ChannelEvent::Failed {
        message: "Update Sovra and try again.".into(),
        retry_after: None,
    });
    until(
        &client,
        &mut state,
        |event| matches!(event, ConnectionEvent::Notice(notice) if notice.contains("Update Sovra")),
    )
    .await;
    assert!(
        matches!(
            state.whatsapp,
            WhatsAppStatus::Connected { online: false, .. }
        ),
        "still linked, shown as not connected: {:?}",
        state.whatsapp
    );
    assert!(state.waiting_for_reconnect.contains(&ChannelKind::WhatsApp));
    assert_eq!(state.notice.as_deref(), Some("Update Sovra and try again."));
    assert_eq!(whatsapp.starts(), 1, "no try of its own");
    assert!(
        whatsapp.sessions.lock().expect("lock")[0]
            .stopped
            .load(Ordering::SeqCst)
    );

    // Reconnect opens the saved link again: no forgetting, no new QR code.
    send(
        &client,
        ConnectionCommand::Reconnect {
            channel: ChannelKind::WhatsApp,
        },
    );
    until(&client, &mut state, |event| {
        matches!(
            event,
            ConnectionEvent::WaitingForReconnect { waiting: false, .. }
        )
    })
    .await;
    eventually("the saved link is opened again", || whatsapp.starts() == 2).await;
    assert_eq!(whatsapp.forgotten.load(Ordering::SeqCst), forgotten);
    eventually("the new session reports through a new sink", || {
        whatsapp.sessions.lock().expect("lock").len() == 2
    })
    .await;
    whatsapp.emit(ChannelEvent::Connected { device: device() });
    until(&client, &mut state, |event| {
        matches!(
            event,
            ConnectionEvent::StatusChanged(WhatsAppStatus::Connected { online: true, .. })
        )
    })
    .await;
    assert!(state.waiting_for_reconnect.is_empty());

    // A link that is not there cannot be brought back.
    send(
        &client,
        ConnectionCommand::Reconnect {
            channel: ChannelKind::Telegram,
        },
    );
    until(
        &client,
        &mut state,
        |event| matches!(event, ConnectionEvent::Notice(notice) if notice.contains("not linked")),
    )
    .await;
    assert_eq!(telegram.starts(), 0);
    client.shutdown_blocking().expect("shutdown");
}
