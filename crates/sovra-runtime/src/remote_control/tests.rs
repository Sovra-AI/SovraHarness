//! Drive the real actor through Client with an in-process authenticated transport.
use super::*;
use sovra_core::{
    AgentConfig, Command,
    development::UiRequest,
    group::{PeerAddress, TransportError},
    remote_control::{IncomingRequest, RemoteHandshake, RemoteReply},
};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug)]
struct Endpoint {
    incoming: Receiver<Box<dyn RemoteHandshake>>,
    sender: Sender<Box<dyn RemoteHandshake>>,
    closed: AtomicBool,
    addrs: Vec<String>,
    /// What `online` answers; `None` until a test says otherwise.
    online: std::sync::Mutex<Option<bool>>,
}

#[derive(Debug)]
struct Connection {
    peer: DeviceId,
    requests: Receiver<IncomingRequest>,
}

#[derive(Debug)]
struct Handshake(Arc<Connection>);

#[derive(Debug)]
struct Reply(oneshot::Sender<RemoteResponse>);

#[derive(Clone)]
struct Phone(Sender<IncomingRequest>);

impl Endpoint {
    async fn phone(&self, peer: DeviceId) -> Phone {
        let (sender, requests) = async_channel::bounded(8);
        self.sender
            .send(Box::new(Handshake(Arc::new(Connection { peer, requests }))))
            .await
            .unwrap();
        Phone(sender)
    }
}

impl Phone {
    async fn call(&self, operation: RemoteOperation) -> RemoteResponse {
        let (reply, response) = oneshot::channel();
        self.0
            .send(IncomingRequest {
                request: RemoteRequest {
                    version: 1,
                    operation,
                },
                reply: Box::new(Reply(reply)),
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(10), response)
            .await
            .unwrap()
            .unwrap()
    }
}

#[async_trait::async_trait]
impl RemoteEndpoint for Endpoint {
    fn online(&self) -> Option<bool> {
        *self.online.lock().unwrap()
    }
    fn address(&self) -> PeerAddress {
        PeerAddress {
            device: DeviceId([7; 32]),
            relay: None,
            addrs: self.addrs.clone(),
        }
    }
    async fn accept(&self) -> Result<Box<dyn RemoteHandshake>, TransportError> {
        self.incoming
            .recv()
            .await
            .map_err(|_| TransportError::Closed)
    }
    async fn connect(&self, _: &PeerAddress) -> Result<Arc<dyn RemoteConnection>, TransportError> {
        Err(TransportError::Closed)
    }
    async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.incoming.close();
    }
}

#[async_trait::async_trait]
impl RemoteHandshake for Handshake {
    async fn complete(self: Box<Self>) -> Result<Arc<dyn RemoteConnection>, TransportError> {
        Ok(self.0)
    }
}

#[async_trait::async_trait]
impl RemoteConnection for Connection {
    fn peer(&self) -> DeviceId {
        self.peer
    }
    async fn receive(&self) -> Result<IncomingRequest, TransportError> {
        self.requests
            .recv()
            .await
            .map_err(|_| TransportError::Closed)
    }
    async fn request(&self, _: &RemoteRequest) -> Result<RemoteResponse, TransportError> {
        Err(TransportError::Closed)
    }
    fn close(&self) {
        self.requests.close();
    }
}

#[async_trait::async_trait]
impl RemoteReply for Reply {
    async fn send(self: Box<Self>, response: RemoteResponse) -> Result<(), TransportError> {
        self.0.send(response).map_err(|_| TransportError::Closed)
    }
}

struct Fixture(PathBuf, Vec<String>);
impl Fixture {
    fn new() -> Self {
        Self::with_addresses(vec!["127.0.0.1:1234".into()])
    }
    /// A computer whose network reports exactly these addresses.
    fn with_addresses(addrs: Vec<String>) -> Self {
        Self(
            std::env::temp_dir().join(format!("sovra-phone-{}", nonce().unwrap().to_hex())),
            addrs,
        )
    }
    fn start(&self) -> (crate::Client, Receiver<Arc<Endpoint>>) {
        let (config, endpoints) = self.config();
        let client = crate::start_with_services(
            "test",
            AgentConfig::default(),
            crate::RuntimeServices {
                remote_control: Some(config),
                ..crate::RuntimeServices::default()
            },
        )
        .unwrap();
        (client, endpoints)
    }
    /// A configuration whose transport reports every endpoint it opens.
    fn config(&self) -> (RemoteConfig, Receiver<Arc<Endpoint>>) {
        let (output, endpoints) = async_channel::bounded(8);
        let addrs = self.1.clone();
        let config = RemoteConfig {
            directory: self.0.clone(),
            qr: Arc::new(|_| Vec::new()),
            transport: Arc::new(move || {
                let output = output.clone();
                let addrs = addrs.clone();
                Box::pin(async move {
                    let (sender, incoming) = async_channel::bounded(16);
                    let endpoint = Arc::new(Endpoint {
                        incoming,
                        sender,
                        closed: AtomicBool::new(false),
                        addrs,
                        online: std::sync::Mutex::new(None),
                    });
                    output
                        .send(endpoint.clone())
                        .await
                        .map_err(|_| "test observer closed".to_owned())?;
                    Ok(endpoint as Arc<dyn RemoteEndpoint>)
                })
            }),
        };
        (config, endpoints)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn event(client: &crate::Client) -> RemoteEvent {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Event::RemoteControl(event) = client.events().recv().await.unwrap() {
                return *event;
            }
        }
    })
    .await
    .unwrap()
}

async fn state(client: &crate::Client) -> RemoteState {
    loop {
        if let RemoteEvent::State(state) = event(client).await {
            return state;
        }
    }
}

fn send(client: &crate::Client, command: RemoteCommand) {
    client.send(Command::RemoteControl(command)).unwrap();
}

async fn stop(client: &crate::Client, fixture: &Fixture) {
    client.send(Command::Shutdown).unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Ok(file) = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(fixture.0.join("owner.lock"))
                && file.try_lock().is_ok()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn pair_control_stop_reconnect_and_restart_through_client() {
    let fixture = Fixture::new();
    let (client, endpoints) = fixture.start();
    assert_eq!(state(&client).await.generation, None);
    send(&client, RemoteCommand::Start);
    let first = state(&client).await;
    let invitation = first.invitation.clone().unwrap();
    send(&client, RemoteCommand::Start);
    assert_eq!(state(&client).await, first);
    let endpoint = endpoints.recv().await.unwrap();
    let peer = DeviceId([3; 32]);
    let phone = endpoint.phone(peer).await;
    assert!(matches!(
        phone.call(RemoteOperation::Hello {}).await,
        RemoteResponse::Error {
            code: ErrorCode::NotPaired,
            ..
        }
    ));
    assert_eq!(
        phone
            .call(RemoteOperation::Pair {
                secret: invitation.secret,
                name: "Test phone".into()
            })
            .await,
        RemoteResponse::Paired {}
    );
    let paired = state(&client).await;
    assert_eq!(paired.phones.len(), 1);
    assert!(paired.invitation.is_none());
    let RemoteResponse::Ready {
        generation,
        session,
        ..
    } = phone.call(RemoteOperation::Hello {}).await
    else {
        panic!("ready")
    };
    assert_eq!(state(&client).await.connected_phone, Some(peer));
    let call = tokio::runtime::Handle::current().spawn({
        let phone = phone.clone();
        async move {
            phone
                .call(RemoteOperation::Control {
                    generation,
                    session,
                    sequence: 1,
                    revision: None,
                    request: UiRequest::Inspect {},
                })
                .await
        }
    });
    let RemoteEvent::UiRequest {
        request_id,
        phone: observed,
        ..
    } = event(&client).await
    else {
        panic!("UI request")
    };
    assert_eq!(observed, peer);
    send(
        &client,
        RemoteCommand::UiReply {
            generation,
            request_id,
            result: Ok(serde_json::json!({"elements":[]})),
        },
    );
    assert!(matches!(call.await.unwrap(), RemoteResponse::Result { .. }));
    assert!(matches!(
        phone
            .call(RemoteOperation::Control {
                generation,
                session,
                sequence: 1,
                revision: None,
                request: UiRequest::Inspect {}
            })
            .await,
        RemoteResponse::Error {
            code: ErrorCode::StaleSession,
            ..
        }
    ));
    send(&client, RemoteCommand::PairAnother);
    assert!(state(&client).await.invitation.is_some());
    assert!(matches!(
        phone
            .call(RemoteOperation::Control {
                generation,
                session,
                sequence: 2,
                revision: None,
                request: UiRequest::Screenshot {},
            })
            .await,
        RemoteResponse::Error {
            code: ErrorCode::Busy,
            ..
        }
    ));
    send(&client, RemoteCommand::Stop);
    assert_eq!(state(&client).await.generation, None);
    assert!(endpoint.closed.load(Ordering::SeqCst));
    send(&client, RemoteCommand::Start);
    let enabled = state(&client).await;
    assert!(enabled.invitation.is_none());
    assert_ne!(enabled.generation, Some(generation));
    let endpoint = endpoints.recv().await.unwrap();
    let phone = endpoint.phone(peer).await;
    assert!(matches!(
        phone.call(RemoteOperation::Hello {}).await,
        RemoteResponse::Ready { .. }
    ));
    assert_eq!(state(&client).await.connected_phone, Some(peer));
    stop(&client, &fixture).await;
    let (client, endpoints) = fixture.start();
    // Paired and not stopped: the restarted computer listens on its own, with a fresh
    // generation and no pairing code, so a phone away from home reaches it with
    // nobody at the keyboard.
    let restored = state(&client).await;
    assert!(restored.generation.is_some());
    assert_ne!(restored.generation, enabled.generation);
    assert!(restored.invitation.is_none());
    assert_eq!(restored.phones, paired.phones);
    let endpoint = endpoints.recv().await.unwrap();
    let phone = endpoint.phone(peer).await;
    assert!(matches!(
        phone.call(RemoteOperation::Hello {}).await,
        RemoteResponse::Ready { .. }
    ));
    state(&client).await;
    send(&client, RemoteCommand::Forget { device: peer });
    let forgotten = state(&client).await;
    assert_eq!(forgotten.phones, []);
    assert_eq!(forgotten.connected_phone, None);
    let phone = endpoint.phone(peer).await;
    assert!(matches!(
        phone.call(RemoteOperation::Hello {}).await,
        RemoteResponse::Error {
            code: ErrorCode::NotPaired,
            ..
        }
    ));
    stop(&client, &fixture).await;
}

#[tokio::test]
async fn failed_pair_save_does_not_grant_access_and_failed_forget_stops_access() {
    let fixture = Fixture::new();
    let (client, endpoints) = fixture.start();
    state(&client).await;
    send(&client, RemoteCommand::Start);
    let secret = state(&client).await.invitation.unwrap().secret;
    let endpoint = endpoints.recv().await.unwrap();
    let peer = DeviceId([4; 32]);
    let phone = endpoint.phone(peer).await;
    std::fs::create_dir(fixture.0.join("phones.json")).unwrap();
    assert!(matches!(
        phone
            .call(RemoteOperation::Pair {
                secret: secret.clone(),
                name: "Test".into()
            })
            .await,
        RemoteResponse::Error {
            code: ErrorCode::StorageUnavailable,
            ..
        }
    ));
    assert!(matches!(
        phone.call(RemoteOperation::Hello {}).await,
        RemoteResponse::Error {
            code: ErrorCode::NotPaired,
            ..
        }
    ));
    std::fs::remove_dir(fixture.0.join("phones.json")).unwrap();
    assert_eq!(
        phone
            .call(RemoteOperation::Pair {
                secret,
                name: "Test".into()
            })
            .await,
        RemoteResponse::Paired {}
    );
    state(&client).await;
    std::fs::remove_file(fixture.0.join("phones.json")).unwrap();
    std::fs::create_dir(fixture.0.join("phones.json")).unwrap();
    send(&client, RemoteCommand::Forget { device: peer });
    let failed = state(&client).await;
    assert_eq!(failed.generation, None);
    assert_eq!(failed.phones.len(), 1);
    assert!(failed.error.unwrap().contains("not forgotten"));
    assert!(endpoint.closed.load(Ordering::SeqCst));
    stop(&client, &fixture).await;
}

#[tokio::test]
async fn corrupt_storage_and_second_owner_fail_closed() {
    let fixture = Fixture::new();
    crate::private_storage::write_private(&fixture.0, "phones.json", &"corrupt")
        .await
        .unwrap();
    let (client, endpoints) = fixture.start();
    assert!(state(&client).await.error.is_some());
    send(&client, RemoteCommand::Start);
    assert_eq!(state(&client).await.generation, None);
    assert!(endpoints.is_empty());
    client.send(Command::Shutdown).unwrap();
    // The lock is released by a failed load; repair explicitly before the next start.
    crate::private_storage::write_private(
        &fixture.0,
        "phones.json",
        &Vec::<sovra_core::remote_control::PairedPhone>::new(),
    )
    .await
    .unwrap();
    let (owner, _) = fixture.start();
    assert!(state(&owner).await.error.is_none());
    let (second, endpoints) = fixture.start();
    assert!(state(&second).await.error.is_some());
    send(&second, RemoteCommand::Start);
    assert_eq!(state(&second).await.generation, None);
    assert!(endpoints.is_empty());
    second.send(Command::Shutdown).unwrap();
    stop(&owner, &fixture).await;
}

#[tokio::test]
async fn a_late_connected_message_cannot_retain_a_finished_connection() {
    let (events, _) = async_channel::unbounded();
    let mut actor = Actor::new(None, events, RemoteData::none()).await;
    let generation = DeviceId([8; 32]);
    actor.state.generation = Some(generation);
    let (_, requests) = async_channel::bounded(1);
    let connection = Arc::new(Connection {
        peer: DeviceId([9; 32]),
        requests,
    });
    actor.record_connection(generation, 1, connection.clone());
    assert!(connection.requests.is_closed());
    assert_eq!(actor.connections.len(), 0);
}

/// Regression (17.1): a computer with more than 16 network addresses (several
/// network cards, containers, a VPN) could not show a pairing code at all.
#[tokio::test]
async fn a_computer_with_many_network_addresses_still_gets_a_pairing_code() {
    let mut addrs: Vec<String> = (0..39).map(|n| format!("172.17.0.{n}:1234")).collect();
    addrs.push("192.168.1.20:1234".into());
    let fixture = Fixture::with_addresses(addrs);
    let (client, _endpoints) = fixture.start();
    assert_eq!(state(&client).await.generation, None);
    send(&client, RemoteCommand::Start);
    let started = state(&client).await;
    assert_eq!(started.error, None);
    let invitation = started.invitation.expect("a pairing code is shown");
    assert_eq!(invitation.address.addrs.len(), PairingTicket::MAX_ADDRS);
    assert_eq!(
        invitation.address.addrs[0], "192.168.1.20:1234",
        "the home network address is kept, ahead of container ones"
    );
    invitation.encode().expect("fits a pairing code");
    stop(&client, &fixture).await;
}

/// Regression (7.32): with every place taken, the longest-connected phone that
/// is not paired is hung up on, so a paired phone can get in; a paired phone is
/// never the one to go, and nothing happens while there is room.
#[tokio::test]
async fn a_full_table_makes_room_by_dropping_an_unpaired_phone() {
    let (events, _) = async_channel::unbounded();
    let mut actor = Actor::new(None, events, RemoteData::none()).await;
    let paired = DeviceId([1; 32]);
    actor.policy = RemoteAccess::restore(
        vec![sovra_core::remote_control::PairedPhone {
            device: paired,
            name: "My phone".into(),
        }],
        false,
    )
    .unwrap();
    let mut connections = Vec::new();
    // The phones' ends, kept so each connection stays open until it is closed here.
    let mut phones = Vec::new();
    // The paired phone connected first; fourteen strangers followed.
    for id in 1..=15u64 {
        let (phone, requests) = async_channel::bounded::<IncomingRequest>(1);
        phones.push(phone);
        let peer = if id == 1 {
            paired
        } else {
            DeviceId([u8::try_from(id).unwrap() + 100; 32])
        };
        let connection = Arc::new(Connection { peer, requests });
        actor.connections.insert(id, connection.clone());
        actor.tasks.spawn(std::future::pending());
        connections.push(connection);
    }
    actor.make_room();
    assert!(
        connections.iter().all(|c| !c.requests.is_closed()),
        "with a place free nobody is hung up on"
    );
    // The sixteenth place is taken by a phone still connecting.
    actor.tasks.spawn(std::future::pending());
    actor.make_room();
    let closed: Vec<bool> = connections.iter().map(|c| c.requests.is_closed()).collect();
    assert!(!closed[0], "the paired phone stays");
    assert!(closed[1], "the longest-connected unpaired phone goes");
    assert_eq!(closed.iter().filter(|closed| **closed).count(), 1);
}

#[test]
fn only_a_gap_in_time_counts_as_sleep() {
    let second = Duration::from_secs(1);
    let ten_minutes = Duration::from_secs(600);
    assert!(!slept(second, second), "an ordinary tick");
    assert!(!slept(second, Duration::ZERO), "a clock set backwards");
    assert!(slept(second, ten_minutes), "macOS and Linux");
    assert!(slept(ten_minutes, ten_minutes), "Windows");
}

/// Regression (#61): after the computer slept, a paired phone could not get back
/// in until it was forgotten and paired again.
#[tokio::test]
async fn waking_from_sleep_reopens_phone_access_and_keeps_phones_paired() {
    let fixture = Fixture::new();
    let (config, endpoints) = fixture.config();
    let (events, _published) = async_channel::unbounded();
    let mut actor = Actor::new(Some(config), events, RemoteData::none()).await;
    actor.policy = RemoteAccess::restore(
        vec![sovra_core::remote_control::PairedPhone {
            device: DeviceId([1; 32]),
            name: "My phone".into(),
        }],
        false,
    )
    .unwrap();
    actor.command(RemoteCommand::Start).await;
    let before = endpoints.recv().await.unwrap();
    let generation = actor.state.generation;
    let second = Duration::from_secs(1);
    let night = Duration::from_hours(8);

    let (now, wall) = actor.last_tick;
    actor.restart_after_sleep(now + second, wall + second).await;
    assert!(!before.closed.load(Ordering::SeqCst), "awake: left alone");

    let (now, wall) = actor.last_tick;
    actor.restart_after_sleep(now + second, wall + night).await;
    assert!(before.closed.load(Ordering::SeqCst));
    let after = endpoints.try_recv().expect("a fresh endpoint is opened");
    assert!(!after.closed.load(Ordering::SeqCst));
    assert!(actor.state.generation.is_some());
    assert_ne!(actor.state.generation, generation);
    assert_eq!(actor.policy.phones().len(), 1);

    actor.command(RemoteCommand::Stop).await;
    let (now, wall) = actor.last_tick;
    actor.restart_after_sleep(now + second, wall + night).await;
    assert_eq!(actor.state.generation, None, "Stop holds through sleep");
    assert!(endpoints.try_recv().is_err());
}

/// Regression: joining a VPN while awake left phone access off every relay until Sovra
/// was restarted, so a phone away from home had to be forgotten and paired again.
#[tokio::test]
async fn phone_access_cut_off_from_every_relay_is_opened_afresh() {
    let fixture = Fixture::new();
    let (config, endpoints) = fixture.config();
    let (events, _published) = async_channel::unbounded();
    let mut actor = Actor::new(Some(config), events, RemoteData::none()).await;
    actor.policy = RemoteAccess::restore(
        vec![sovra_core::remote_control::PairedPhone {
            device: DeviceId([1; 32]),
            name: "My phone".into(),
        }],
        false,
    )
    .unwrap();
    actor.command(RemoteCommand::Start).await;
    let first = endpoints.recv().await.unwrap();
    let generation = actor.state.generation;
    let start = Instant::now();
    let just_under = FIRST_CUT_OFF_RESTART.saturating_sub(Duration::from_secs(1));

    // Reachable on this network only: nothing to watch, however long it lasts.
    actor.restart_when_cut_off(start).await;
    actor
        .restart_when_cut_off(start + Duration::from_hours(1))
        .await;
    assert!(!first.closed.load(Ordering::SeqCst));

    // A relay blip that heals by itself is left alone.
    *first.online.lock().unwrap() = Some(false);
    actor.restart_when_cut_off(start).await;
    actor.restart_when_cut_off(start + just_under).await;
    *first.online.lock().unwrap() = Some(true);
    actor
        .restart_when_cut_off(start + FIRST_CUT_OFF_RESTART)
        .await;
    assert!(!first.closed.load(Ordering::SeqCst), "back by itself");

    // Cut off for good: opened afresh, the phone still paired.
    *first.online.lock().unwrap() = Some(false);
    let lost = start + Duration::from_mins(5);
    actor.restart_when_cut_off(lost).await;
    actor.restart_when_cut_off(lost + just_under).await;
    assert!(!first.closed.load(Ordering::SeqCst), "not yet");
    actor
        .restart_when_cut_off(lost + FIRST_CUT_OFF_RESTART)
        .await;
    assert!(first.closed.load(Ordering::SeqCst));
    let second = endpoints.try_recv().expect("a fresh endpoint is opened");
    assert!(actor.state.generation.is_some());
    assert_ne!(actor.state.generation, generation);
    assert_eq!(actor.policy.phones().len(), 1);

    // No Internet at all: the next restart waits twice as long.
    *second.online.lock().unwrap() = Some(false);
    let again = lost + Duration::from_mins(5);
    actor.restart_when_cut_off(again).await;
    actor
        .restart_when_cut_off(again + FIRST_CUT_OFF_RESTART)
        .await;
    assert!(!second.closed.load(Ordering::SeqCst), "the wait has grown");
    actor
        .restart_when_cut_off(again + FIRST_CUT_OFF_RESTART * 2)
        .await;
    assert!(second.closed.load(Ordering::SeqCst));
    let third = endpoints.try_recv().expect("opened afresh again");

    // A pairing code on screen is never dropped by this.
    *third.online.lock().unwrap() = Some(false);
    actor.command(RemoteCommand::PairAnother).await;
    assert!(actor.state.invitation.is_some());
    let pairing = again + Duration::from_hours(1);
    actor.restart_when_cut_off(pairing).await;
    actor
        .restart_when_cut_off(pairing + MAX_CUT_OFF_RESTART)
        .await;
    assert!(!third.closed.load(Ordering::SeqCst));
    assert!(actor.state.invitation.is_some());

    // Stop holds: nothing is opened for a stopped computer.
    actor.command(RemoteCommand::Stop).await;
    actor
        .restart_when_cut_off(pairing + Duration::from_hours(2))
        .await;
    assert_eq!(actor.state.generation, None);
    assert!(endpoints.try_recv().is_err());
}

#[test]
fn a_reply_deadline_grows_with_the_reply() {
    assert_eq!(reply_deadline(0), Duration::from_secs(5));
    assert_eq!(reply_deadline(1024 * 1024), Duration::from_secs(25));
    // A snapshot of a busy window (~100 KB) gets about two extra seconds.
    assert_eq!(
        reply_deadline(100 * 1024),
        Duration::from_millis(5000 + 1953)
    );
    assert_eq!(reply_deadline(8 * 1024 * 1024), Duration::from_secs(165));
}

#[tokio::test]
async fn hello_says_where_the_computer_is_and_an_explicit_stop_holds_across_restarts() {
    // A public address the router mapped, and a loopback one that ranks last.
    let fixture =
        Fixture::with_addresses(vec!["127.0.0.1:1234".into(), "203.0.113.10:49152".into()]);
    let (client, endpoints) = fixture.start();
    assert_eq!(
        state(&client).await.generation,
        None,
        "nothing paired yet, so nothing to listen for"
    );
    send(&client, RemoteCommand::Start);
    let invitation = state(&client).await.invitation.unwrap();
    let endpoint = endpoints.recv().await.unwrap();
    let peer = DeviceId([5; 32]);
    let phone = endpoint.phone(peer).await;
    assert_eq!(
        phone
            .call(RemoteOperation::Pair {
                secret: invitation.secret,
                name: "Away phone".into()
            })
            .await,
        RemoteResponse::Paired {}
    );
    state(&client).await;
    let RemoteResponse::Ready { address, .. } = phone.call(RemoteOperation::Hello {}).await else {
        panic!("ready")
    };
    assert_eq!(address.device, DeviceId([7; 32]));
    assert_eq!(
        address.addrs,
        vec!["203.0.113.10:49152".to_owned(), "127.0.0.1:1234".to_owned()],
        "the addresses a phone should dial, best first, like a pairing code"
    );
    state(&client).await;
    send(&client, RemoteCommand::Stop);
    assert_eq!(state(&client).await.generation, None);
    stop(&client, &fixture).await;
    let (client, _endpoints) = fixture.start();
    let restored = state(&client).await;
    assert_eq!(
        restored.generation, None,
        "an explicit Stop holds across restarts"
    );
    assert_eq!(restored.phones.len(), 1);
    stop(&client, &fixture).await;
}

#[tokio::test]
async fn a_paired_phone_reads_records_without_the_window() {
    use sovra_core::remote_control::DataQuery;
    let fixture = Fixture::new();
    let (client, endpoints) = fixture.start();
    state(&client).await;
    send(&client, RemoteCommand::Start);
    let invitation = state(&client).await.invitation.unwrap();
    let endpoint = endpoints.recv().await.unwrap();
    let peer = DeviceId([6; 32]);
    let phone = endpoint.phone(peer).await;
    let data = |sequence: u32, generation: DeviceId, session: DeviceId, query: DataQuery| {
        RemoteOperation::Data {
            generation,
            session,
            sequence,
            query,
        }
    };
    assert!(
        matches!(
            phone
                .call(data(
                    1,
                    DeviceId([0; 32]),
                    DeviceId([0; 32]),
                    DataQuery::Skills {}
                ))
                .await,
            RemoteResponse::Error {
                // A guessed generation is refused before pairing is even checked.
                code: ErrorCode::StaleSession | ErrorCode::NotPaired,
                ..
            }
        ),
        "a stranger reads nothing"
    );
    assert_eq!(
        phone
            .call(RemoteOperation::Pair {
                secret: invitation.secret,
                name: "Reader".into()
            })
            .await,
        RemoteResponse::Paired {}
    );
    state(&client).await;
    let RemoteResponse::Ready {
        generation,
        session,
        ..
    } = phone.call(RemoteOperation::Hello {}).await
    else {
        panic!("ready")
    };
    state(&client).await;
    let RemoteResponse::Result { value: skills } = phone
        .call(data(1, generation, session, DataQuery::Skills {}))
        .await
    else {
        panic!("skills")
    };
    assert!(
        !skills["skills"].as_array().unwrap().is_empty(),
        "the built-in skills are there without any store"
    );
    let RemoteResponse::Result { value: chats } = phone
        .call(data(
            2,
            generation,
            session,
            DataQuery::Chats { limit: None },
        ))
        .await
    else {
        panic!("chats")
    };
    assert_eq!(
        chats,
        serde_json::json!({"chats": [], "total": 0, "open": null})
    );
    let RemoteResponse::Result { value: schedules } = phone
        .call(data(3, generation, session, DataQuery::Schedules {}))
        .await
    else {
        panic!("schedules")
    };
    assert_eq!(schedules["schedules"], serde_json::json!([]));
    assert!(schedules["time_zone"].is_string());
    assert!(matches!(
        phone
            .call(data(
                4,
                generation,
                session,
                DataQuery::Messages {
                    chat: "nowhere".into(),
                    before: None,
                    limit: None
                }
            ))
            .await,
        RemoteResponse::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));
    // Reads and controls share one sequence: 4 was used by the read above.
    assert!(matches!(
        phone
            .call(RemoteOperation::Control {
                generation,
                session,
                sequence: 4,
                revision: None,
                request: UiRequest::Inspect {},
            })
            .await,
        RemoteResponse::Error {
            code: ErrorCode::StaleSession,
            ..
        }
    ));
    // The window reports the conversation it shows; reads then name it, so the phone
    // opens the chat its typing goes into. The command loop applies it on its own
    // time, so read until it shows; each read takes the next sequence.
    client
        .send(Command::ConversationShown {
            session_id: "chat-c1".into(),
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut sequence = 5;
    loop {
        let RemoteResponse::Result { value: chats } = phone
            .call(data(
                sequence,
                generation,
                session,
                DataQuery::Chats { limit: None },
            ))
            .await
        else {
            panic!("chats")
        };
        if chats["open"] == "chat-c1" {
            break;
        }
        assert!(
            chats["open"].is_null(),
            "only the shown conversation is named"
        );
        assert!(
            Instant::now() < deadline,
            "the shown conversation reaches the phone"
        );
        sequence += 1;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    stop(&client, &fixture).await;
}
