//! Drive the real actor through Client with an in-process authenticated transport.
use super::*;
use sovra_core::{
    AgentConfig, Command,
    development::UiRequest,
    group::{PeerAddress, TransportError},
    remote_control::{IncomingRequest, RemoteHandshake, RemoteReply},
};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU16, AtomicU64, Ordering};

#[derive(Debug)]
struct Endpoint {
    incoming: Receiver<Box<dyn RemoteHandshake>>,
    sender: Sender<Box<dyn RemoteHandshake>>,
    closed: AtomicBool,
    address: PeerAddress,
    /// What `online` answers; `None` until a test says otherwise.
    online: std::sync::Mutex<Option<bool>>,
    relay_health: std::sync::Mutex<Option<sovra_core::remote_control::RelayHealth>>,
    fingerprint: std::sync::Mutex<Option<u64>>,
    notify_count: std::sync::atomic::AtomicUsize,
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
        self.admit(peer).await
    }

    /// The phone dials an address it saved. The listener accepts it only when that
    /// address still names this computer's key and a relay or direct address it has.
    async fn dial(&self, peer: DeviceId, dialed: &PeerAddress) -> Option<Phone> {
        let same_key = dialed.device == self.address.device;
        let same_relay = dialed.relay.is_some() && dialed.relay == self.address.relay;
        let same_direct = dialed
            .addrs
            .iter()
            .any(|addr| self.address.addrs.contains(addr));
        if same_key && (same_relay || same_direct) {
            Some(self.admit(peer).await)
        } else {
            None
        }
    }

    async fn admit(&self, peer: DeviceId) -> Phone {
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
    fn listening_sockets(&self) -> Vec<std::net::SocketAddr> {
        self.address
            .addrs
            .iter()
            .filter_map(|s| s.parse().ok())
            .collect()
    }

    fn online(&self) -> Option<bool> {
        *self.online.lock().unwrap()
    }
    fn relay_health(&self) -> Option<sovra_core::remote_control::RelayHealth> {
        if let Some(health) = *self.relay_health.lock().unwrap() {
            return Some(health);
        }
        self.online()
            .map(|up| sovra_core::remote_control::RelayHealth {
                total: 1,
                connected: usize::from(up),
                primary_connected: up,
            })
    }
    async fn notify_network_change(&self) {
        self.notify_count.fetch_add(1, Ordering::SeqCst);
    }
    fn network_fingerprint(&self) -> Option<u64> {
        *self.fingerprint.lock().unwrap()
    }
    fn address(&self) -> PeerAddress {
        self.address.clone()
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
    fn revoke(&self) {
        self.close();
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
        self.start_with_plugins(None)
    }
    fn start_with_plugins(
        &self,
        plugins: Option<Arc<dyn sovra_core::plugins::PluginStore>>,
    ) -> (crate::Client, Receiver<Arc<Endpoint>>) {
        let (output, endpoints) = async_channel::bounded(8);
        let addrs = self.1.clone();
        let client = crate::start_with_services(
            "test",
            AgentConfig::default(),
            crate::RuntimeServices {
                plugins,
                remote_control: Some(RemoteConfig {
                    directory: self.0.clone(),
                    qr: Arc::new(|_| Vec::new()),
                    transport: Arc::new(move |_preserve| {
                        let output = output.clone();
                        let addrs = addrs.clone();
                        Box::pin(async move {
                            let (sender, incoming) = async_channel::bounded(16);
                            let endpoint = Arc::new(Endpoint {
                                incoming,
                                sender,
                                closed: AtomicBool::new(false),
                                address: PeerAddress {
                                    device: DeviceId([7; 32]),
                                    relay: None,
                                    addrs,
                                },
                                online: std::sync::Mutex::new(None),
                                relay_health: std::sync::Mutex::new(None),
                                fingerprint: std::sync::Mutex::new(None),
                                notify_count: std::sync::atomic::AtomicUsize::new(0),
                            });
                            output
                                .send(endpoint.clone())
                                .await
                                .map_err(|_| "test observer closed".to_owned())?;
                            Ok(endpoint as Arc<dyn RemoteEndpoint>)
                        })
                    }),
                    clock: None,
                    tick_every: None,
                }),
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
            transport: Arc::new(move |_preserve| {
                let output = output.clone();
                let addrs = addrs.clone();
                Box::pin(async move {
                    let (sender, incoming) = async_channel::bounded(16);
                    let endpoint = Arc::new(Endpoint {
                        incoming,
                        sender,
                        closed: AtomicBool::new(false),
                        address: PeerAddress {
                            device: DeviceId([7; 32]),
                            relay: None,
                            addrs,
                        },
                        online: std::sync::Mutex::new(None),
                        relay_health: std::sync::Mutex::new(None),
                        fingerprint: std::sync::Mutex::new(None),
                        notify_count: std::sync::atomic::AtomicUsize::new(0),
                    });
                    output
                        .send(endpoint.clone())
                        .await
                        .map_err(|_| "test observer closed".to_owned())?;
                    Ok(endpoint as Arc<dyn RemoteEndpoint>)
                })
            }),
            clock: None,
            tick_every: None,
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
    assert!(forgotten.generation.is_none());
    assert!(endpoint.closed.load(Ordering::SeqCst));
    stop(&client, &fixture).await;
    let (client, _) = fixture.start();
    let restored = state(&client).await;
    assert!(restored.phones.is_empty() && restored.generation.is_none());
    stop(&client, &fixture).await;
}

#[tokio::test]
async fn disconnect_only_revokes_the_authenticated_sender_and_stops_on_last_phone() {
    let fixture = Fixture::new();
    let (client, endpoints) = fixture.start();
    state(&client).await;
    send(&client, RemoteCommand::Start);
    let first = state(&client).await;
    let endpoint = endpoints.recv().await.unwrap();
    let stranger = endpoint.phone(DeviceId([9; 32])).await;
    assert!(matches!(
        stranger.call(RemoteOperation::Disconnect {}).await,
        RemoteResponse::Error {
            code: ErrorCode::NotPaired,
            ..
        }
    ));
    let mut invitation = first.invitation.unwrap();
    let mut phones = Vec::new();
    for n in [1, 2] {
        let phone = endpoint.phone(DeviceId([n; 32])).await;
        assert_eq!(
            phone
                .call(RemoteOperation::Pair {
                    secret: invitation.secret,
                    name: format!("Phone {n}")
                })
                .await,
            RemoteResponse::Paired {}
        );
        state(&client).await;
        phones.push(phone);
        send(&client, RemoteCommand::PairAnother);
        invitation = state(&client).await.invitation.unwrap();
    }
    for (index, phone) in phones.iter().enumerate() {
        let (reply, _response) = oneshot::channel();
        phone
            .0
            .send(IncomingRequest {
                request: RemoteRequest {
                    version: 1,
                    operation: RemoteOperation::Disconnect {},
                },
                reply: Box::new(Reply(reply)),
            })
            .await
            .unwrap();
        let after = state(&client).await;
        assert!(phone.0.is_closed());
        if index == 0 {
            assert_eq!(after.phones.len(), 1);
            assert_eq!(after.phones[0].device, DeviceId([2; 32]));
            assert_eq!(after.generation, first.generation);
        } else {
            assert_eq!(
                after.phones,
                [] as [sovra_core::remote_control::PairedPhone; 0]
            );
            assert!(after.invitation.is_none() && after.generation.is_none());
            assert!(endpoint.closed.load(Ordering::SeqCst));
        }
    }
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
    assert!(failed.error.unwrap().contains("could not be disconnected"));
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
    send(&client, RemoteCommand::NamedPairing("Work".into()));
    let started = state(&client).await;
    assert_eq!(started.error, None);
    let invitation = started.invitation.expect("a pairing code is shown");
    assert_eq!(invitation.computer_name, "Work");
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
    // The paired phone connected first; thirty strangers followed.
    for id in 1..(MAX_CONNECTIONS as u64) {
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
    // The final place is taken by a phone still connecting.
    actor.tasks.spawn(std::future::pending());
    actor.make_room();
    let closed: Vec<bool> = connections.iter().map(|c| c.requests.is_closed()).collect();
    assert!(!closed[0], "the paired phone stays");
    assert!(closed[1], "the longest-connected unpaired phone goes");
    assert_eq!(closed.iter().filter(|closed| **closed).count(), 1);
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

#[tokio::test(start_paused = true)]
async fn a_slow_record_read_or_folder_check_can_finish_before_the_worker_replies() {
    let generation = DeviceId([1; 32]);
    let session = DeviceId([2; 32]);
    let (sender, requests) = async_channel::bounded(1);
    let phone = Phone(sender);
    let handshake = Handshake(Arc::new(Connection {
        peer: DeviceId([3; 32]),
        requests,
    }));
    let (messages, actor) = async_channel::bounded(2);
    let worker = tokio::runtime::Handle::current().spawn(worker::serve(
        1,
        generation,
        Box::new(handshake),
        messages,
    ));
    assert!(matches!(
        actor.recv().await.unwrap(),
        WorkerMessage::Connected { .. }
    ));
    for operation in [
        RemoteOperation::Data {
            generation,
            session,
            sequence: 1,
            query: DataQuery::Agents { limit: None },
        },
        RemoteOperation::Agent {
            generation,
            session,
            sequence: 2,
            request: sovra_core::remote_control::AgentOperation::OpenProject {
                folder: "/garden".into(),
                new_folder: None,
            },
        },
    ] {
        let success = RemoteResponse::Result {
            value: serde_json::json!({}),
        };
        let answer = async {
            let WorkerMessage::Request { reply, .. } = actor.recv().await.unwrap() else {
                panic!("expected one request");
            };
            tokio::time::sleep(Duration::from_secs(9)).await;
            reply
                .send(success.clone())
                .expect("the worker must wait for the actor");
        };
        let (response, ()) = tokio::join!(phone.call(operation), answer);
        assert_eq!(response, success);
    }
    drop(phone);
    worker.await.unwrap();
}

#[test]
fn a_reply_allows_a_slow_link_but_bounds_stalled_writes() {
    let result = |size| RemoteResponse::Result {
        value: serde_json::Value::String("a".repeat(size)),
    };
    // A busy window on a 10 KiB/s link takes 10 s even without any interruption.
    assert!(reply_deadline(&result(100 * 1024)) > Duration::from_secs(20));
    assert!(reply_deadline(&result(1024 * 1024)) > Duration::from_secs(100));
    assert_eq!(
        reply_deadline(&result(2 * 1024 * 1024)),
        Duration::from_secs(180)
    );
    assert_eq!(
        reply_deadline(&failure(ErrorCode::NotPaired, "Pair this phone first.")),
        IO_TIMEOUT,
    );
}

#[tokio::test]
async fn failed_name_save_keeps_the_current_code_and_allows_retry() {
    let fixture = Fixture::new();
    let (client, _endpoints) = fixture.start();
    state(&client).await;
    send(&client, RemoteCommand::Start);
    let before = state(&client).await;
    let path = fixture.0.join(storage::NAME_FILE);
    std::fs::create_dir(&path).unwrap();
    send(&client, RemoteCommand::SaveComputerName("Home".into()));
    let failed = state(&client).await;
    assert!(failed.name_error.is_some());
    assert_eq!(failed.computer_name, None);
    assert_eq!(failed.invitation, before.invitation);
    std::fs::remove_dir(path).unwrap();
    send(&client, RemoteCommand::SaveComputerName("Home".into()));
    let saved = state(&client).await;
    assert!(saved.name_error.is_none());
    assert_eq!(saved.invitation.unwrap().computer_name, "Home");
    stop(&client, &fixture).await;
}

#[tokio::test]
async fn saving_a_computer_name_does_not_enable_access_and_survives_restart() {
    let fixture = Fixture::new();
    let (client, endpoints) = fixture.start();
    assert_eq!(state(&client).await.computer_name, None);
    send(&client, RemoteCommand::SaveComputerName("  Home  ".into()));
    let saved = state(&client).await;
    assert_eq!(saved.computer_name.as_deref(), Some("Home"));
    assert!(saved.generation.is_none() && endpoints.is_empty());
    for invalid in ["a\nb".into(), "é".repeat(41)] {
        send(&client, RemoteCommand::SaveComputerName(invalid));
        let failed = state(&client).await;
        assert!(failed.name_error.is_some());
        assert_eq!(failed.computer_name, saved.computer_name);
    }
    stop(&client, &fixture).await;
    let (client, _endpoints) = fixture.start();
    assert_eq!(state(&client).await.computer_name, saved.computer_name);
    send(&client, RemoteCommand::Start);
    let ticket = state(&client).await.invitation.unwrap();
    assert_eq!(ticket.computer_name, "Home");
    send(&client, RemoteCommand::SaveComputerName(String::new()));
    let reset = state(&client).await;
    assert_eq!(reset.computer_name.as_deref(), Some(""));
    let replacement = reset.invitation.unwrap();
    assert_eq!(replacement.computer_name, "");
    assert_ne!(replacement.secret, ticket.secret);
    stop(&client, &fixture).await;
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
    send(&client, RemoteCommand::SaveComputerName("Studio".into()));
    let renamed = state(&client).await;
    assert!(renamed.invitation.is_none());
    assert_eq!(renamed.phones[0].device, peer);
    let RemoteResponse::Ready {
        address,
        computer_name,
        ..
    } = phone.call(RemoteOperation::Hello {}).await
    else {
        panic!("ready")
    };
    assert_eq!(computer_name.as_deref(), Some("Studio"));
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

/// Closing the window must not end a Sovra whose phone access is only between two tries.
#[tokio::test]
async fn access_that_could_not_start_says_that_it_is_coming_back_until_it_is_stopped() {
    let fixture = Fixture::new();
    crate::private_storage::write_private(
        &fixture.0,
        "phones.json",
        &[sovra_core::remote_control::PairedPhone {
            device: DeviceId([5; 32]),
            name: "Away phone".into(),
        }],
    )
    .await
    .unwrap();
    crate::private_storage::write_private(&fixture.0, storage::KEEP_ON_FILE, &true)
        .await
        .unwrap();
    let (mut config, _endpoints) = fixture.config();
    config.transport = Arc::new(|_| Box::pin(async { Err("No network.".to_owned()) }));
    let client = crate::start_with_services(
        "test",
        AgentConfig::default(),
        crate::RuntimeServices {
            remote_control: Some(config),
            ..crate::RuntimeServices::default()
        },
    )
    .unwrap();
    let failed = state(&client).await;
    assert_eq!(failed.generation, None);
    assert!(failed.coming_back, "Sovra tries again by itself");
    send(&client, RemoteCommand::Stop);
    assert!(!state(&client).await.coming_back);
    stop(&client, &fixture).await;
}

#[tokio::test]
async fn a_paired_phone_reads_records_without_the_window() {
    use sovra_core::artifacts::{
        ArtifactCommand, ArtifactDraft, ArtifactEvent, ArtifactKind, ArtifactSource,
    };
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
    let html = "<button onclick='this.textContent=1'>Count</button>";
    client
        .send(Command::Artifacts(ArtifactCommand::Save(ArtifactDraft {
            title: "Counter".into(),
            kind: ArtifactKind::Webpage,
            language: "html".into(),
            content: html.into(),
            source: ArtifactSource {
                session_id: "chat-c1".into(),
                ..Default::default()
            },
        })))
        .unwrap();
    let saved = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Event::Artifacts(ArtifactEvent::Saved(saved)) =
                client.events().recv().await.unwrap()
            {
                break saved;
            }
        }
    })
    .await
    .unwrap();
    let RemoteResponse::Result { value } = phone
        .call(data(
            sequence + 1,
            generation,
            session,
            DataQuery::Outputs {
                chat: "chat-c1".into(),
            },
        ))
        .await
    else {
        panic!("result list")
    };
    assert_eq!(value["outputs"][0]["id"], saved.id);
    let RemoteResponse::Result { value } = phone
        .call(data(
            sequence + 2,
            generation,
            session,
            DataQuery::Output {
                chat: "chat-c1".into(),
                id: saved.id,
                updated_at_ms: saved.updated_at.0,
                offset: 0,
            },
        ))
        .await
    else {
        panic!("website content")
    };
    let RemoteResponse::Result { value: groups } = phone
        .call(data(
            sequence + 3,
            generation,
            session,
            DataQuery::Groups {},
        ))
        .await
    else {
        panic!("group summary")
    };
    assert!(groups["summary"].as_str().unwrap().contains("groups"));
    assert_eq!(groups.as_object().unwrap().len(), 1);
    assert_eq!(value["text"], html);
    assert!(value["next"].is_null());
    stop(&client, &fixture).await;
}

mod agents;
mod connections;
mod knowledge;
mod workspaces;

/// Clocks the actor reads on each tick. Extra time is added on top of the real
/// clocks, so a test can show a wall-clock jump (macOS, Linux) or both clocks
/// jumping (Windows) without sleeping the machine.
struct ManualClock {
    mono_base: Instant,
    wall_base: SystemTime,
    mono_extra_ms: AtomicU64,
    wall_extra_ms: AtomicI64,
}

impl ManualClock {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            mono_base: Instant::now(),
            wall_base: SystemTime::now(),
            mono_extra_ms: AtomicU64::new(0),
            wall_extra_ms: AtomicI64::new(0),
        })
    }

    fn add_mono(&self, extra: Duration) {
        let ms = u64::try_from(extra.as_millis()).unwrap_or(u64::MAX);
        self.mono_extra_ms.fetch_add(ms, Ordering::SeqCst);
    }

    fn add_wall(&self, extra: Duration) {
        let ms = i64::try_from(extra.as_millis()).unwrap_or(i64::MAX);
        self.wall_extra_ms.fetch_add(ms, Ordering::SeqCst);
    }

    fn rewind_wall(&self, back: Duration) {
        let ms = i64::try_from(back.as_millis()).unwrap_or(i64::MAX);
        self.wall_extra_ms.fetch_sub(ms, Ordering::SeqCst);
    }
}

impl RemoteClock for ManualClock {
    fn monotonic(&self) -> Instant {
        self.mono_base
            + self.mono_base.elapsed()
            + Duration::from_millis(self.mono_extra_ms.load(Ordering::SeqCst))
    }

    fn wall(&self) -> SystemTime {
        let elapsed = SystemTime::now()
            .duration_since(self.wall_base)
            .unwrap_or_default();
        let extra = self.wall_extra_ms.load(Ordering::SeqCst);
        let forward = self
            .wall_base
            .checked_add(elapsed)
            .unwrap_or(self.wall_base);
        if extra >= 0 {
            forward
                .checked_add(Duration::from_millis(extra.cast_unsigned()))
                .unwrap_or(forward)
        } else {
            forward
                .checked_sub(Duration::from_millis(extra.unsigned_abs()))
                .unwrap_or(forward)
        }
    }
}

impl Fixture {
    /// A listener whose fresh binds take a new direct port. Preserving an address
    /// keeps that port. `relay` is `None` for same-Wi-Fi only.
    fn listen(
        &self,
        relay: Option<String>,
    ) -> (
        crate::Client,
        Receiver<Arc<Endpoint>>,
        RemoteEndpointFactory,
        Arc<ManualClock>,
    ) {
        let (output, endpoints) = async_channel::bounded(8);
        let next_port = Arc::new(AtomicU16::new(40_000));
        let relay_for_bind = relay;
        let clock = ManualClock::new();
        let transport: RemoteEndpointFactory = Arc::new(move |preserve| {
            let output = output.clone();
            let next_port = next_port.clone();
            let relay = relay_for_bind.clone();
            Box::pin(async move {
                let address = preserve.unwrap_or_else(|| {
                    let port = next_port.fetch_add(1, Ordering::SeqCst);
                    PeerAddress {
                        device: DeviceId([7; 32]),
                        relay,
                        addrs: vec![format!("192.0.2.10:{port}")],
                    }
                });
                let (sender, incoming) = async_channel::bounded(16);
                let endpoint = Arc::new(Endpoint {
                    incoming,
                    sender,
                    closed: AtomicBool::new(false),
                    address,
                    online: std::sync::Mutex::new(None),
                    relay_health: std::sync::Mutex::new(None),
                    fingerprint: std::sync::Mutex::new(None),
                    notify_count: std::sync::atomic::AtomicUsize::new(0),
                });
                output
                    .send(endpoint.clone())
                    .await
                    .map_err(|_| "test observer closed".to_owned())?;
                Ok(endpoint as Arc<dyn RemoteEndpoint>)
            })
        });
        let client = crate::start_with_services(
            "test",
            AgentConfig::default(),
            crate::RuntimeServices {
                remote_control: Some(RemoteConfig {
                    directory: self.0.clone(),
                    qr: Arc::new(|_| Vec::new()),
                    transport: Arc::clone(&transport),
                    clock: Some(Arc::clone(&clock) as Arc<dyn RemoteClock>),
                    tick_every: Some(Duration::from_millis(40)),
                }),
                ..crate::RuntimeServices::default()
            },
        )
        .unwrap();
        (client, endpoints, transport, clock)
    }
}

#[test]
fn only_a_gap_in_time_counts_as_sleep() {
    let second = Duration::from_secs(1);
    let night = Duration::from_hours(8);
    assert!(!slept(second, second), "an ordinary tick");
    assert!(!slept(second, Duration::ZERO), "a clock set backwards");
    assert!(
        slept(second, night),
        "macOS and Linux: the monotonic clock stops"
    );
    assert!(slept(night, night), "Windows: both clocks jump");
}

/// Several ticks at the test interval, long enough that a loaded machine still runs one.
async fn wait_for_ticks() {
    tokio::time::sleep(Duration::from_millis(1200)).await;
}

async fn restored_listener(
    endpoints: &Receiver<Arc<Endpoint>>,
    previous: &Endpoint,
) -> Arc<Endpoint> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(next) = endpoints.try_recv() {
            assert!(
                previous.closed.load(Ordering::SeqCst),
                "a new listener opened without closing the one the phone was using"
            );
            return next;
        }
        assert!(
            Instant::now() < deadline,
            "sleep did not open a new listener"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Regression (#61): after the computer sleeps, a paired phone completes Hello and
/// a read on the listener that came back, with the device key and address it already
/// saved. No new invitation and no Forget. An ordinary tick and a clock set
/// backwards leave the listener up. Stop stays stopped across the same gap.
async fn a_paired_phone_reconnects_after_sleep(relay: Option<String>) {
    let fixture = Fixture::new();
    let (client, endpoints, transport, clock) = fixture.listen(relay);
    // The actor publishes "off" before it takes commands. Read that first.
    assert!(state(&client).await.invitation.is_none());
    send(&client, RemoteCommand::Start);
    let invitation = state(&client).await.invitation.expect("a pairing code");
    let endpoint = endpoints.recv().await.unwrap();
    let saved = endpoint.address();
    let peer = DeviceId([3; 32]);
    let phone = endpoint.phone(peer).await;
    assert_eq!(
        phone
            .call(RemoteOperation::Pair {
                secret: invitation.secret,
                name: "My phone".into(),
            })
            .await,
        RemoteResponse::Paired {}
    );
    let paired = state(&client).await;
    assert_eq!(paired.phones.len(), 1);
    assert_eq!(paired.phones[0].device, peer);
    assert!(paired.invitation.is_none());

    // A fresh listen, the one a wake would get if it did not ask to keep the
    // saved address, takes a new direct port. The device key stays.
    let fresh = transport(None).await.expect("a fresh listen binds");
    let probed = endpoints.recv().await.unwrap();
    assert_eq!(probed.address(), fresh.address());
    assert_ne!(
        fresh.address().addrs,
        saved.addrs,
        "a rebind must not keep the fixture's first port frozen"
    );
    assert_eq!(fresh.address().device, saved.device);

    wait_for_ticks().await;
    assert!(
        !endpoint.closed.load(Ordering::SeqCst),
        "an ordinary tick leaves the listener up"
    );
    clock.rewind_wall(Duration::from_secs(120));
    wait_for_ticks().await;
    assert!(
        !endpoint.closed.load(Ordering::SeqCst),
        "a clock set backwards is not sleep"
    );

    let night = Duration::from_hours(8);
    // macOS and Linux: monotonic time barely moves, the wall clock jumps.
    clock.add_wall(night);
    let after_wall = restored_listener(&endpoints, &endpoint).await;
    assert_eq!(after_wall.address(), saved);
    say_hello_and_read(&after_wall, peer, &saved, &client).await;

    // Windows: both clocks jump.
    clock.add_mono(night);
    clock.add_wall(night);
    let after_both = restored_listener(&endpoints, &after_wall).await;
    assert_eq!(after_both.address(), saved);
    say_hello_and_read(&after_both, peer, &saved, &client).await;

    send(&client, RemoteCommand::Stop);
    let stopped = loop {
        let current = state(&client).await;
        if current.generation.is_none() {
            break current;
        }
    };
    assert_eq!(stopped.phones.len(), 1, "Stop remembers the phone");
    assert!(after_both.closed.load(Ordering::SeqCst));
    clock.add_mono(night);
    clock.add_wall(night);
    match tokio::time::timeout(Duration::from_secs(1), endpoints.recv()).await {
        Err(_) => {}
        Ok(Ok(_)) => panic!("Stop opened a listener after sleep"),
        Ok(Err(_)) => panic!("the listener channel closed"),
    }
    stop(&client, &fixture).await;
}

async fn say_hello_and_read(
    endpoint: &Endpoint,
    peer: DeviceId,
    saved: &PeerAddress,
    client: &crate::Client,
) {
    use sovra_core::remote_control::DataQuery;
    let phone = endpoint
        .dial(peer, saved)
        .await
        .expect("the address saved before sleep still reaches this listener");
    let RemoteResponse::Ready {
        generation,
        session,
        address,
        ..
    } = phone.call(RemoteOperation::Hello {}).await
    else {
        panic!("Hello from the paired phone was not ready");
    };
    assert_eq!(
        address.device, saved.device,
        "the device key did not change"
    );
    assert_eq!(address.relay, saved.relay);
    assert_eq!(address.addrs, saved.addrs);
    let RemoteResponse::Result { value } = phone
        .call(RemoteOperation::Data {
            generation,
            session,
            sequence: 1,
            query: DataQuery::Skills {},
        })
        .await
    else {
        panic!("a read after Hello did not return a result");
    };
    assert!(
        !value["skills"]
            .as_array()
            .expect("skills result")
            .is_empty(),
        "the read is answered from this computer's skills"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let current = state(client).await;
        if current.connected_phone == Some(peer) {
            assert!(
                current.invitation.is_none(),
                "reconnecting must not need a new pairing code"
            );
            assert_eq!(current.phones.len(), 1);
            assert_eq!(current.phones[0].device, peer);
            assert!(current.generation.is_some());
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the paired phone was not accepted"
        );
    }
}

#[tokio::test]
async fn a_paired_phone_reconnects_through_the_relay_it_saved_after_sleep() {
    a_paired_phone_reconnects_after_sleep(Some("https://relay.example/".into())).await;
}

#[tokio::test]
async fn a_paired_phone_reconnects_on_the_local_address_it_saved_after_sleep() {
    a_paired_phone_reconnects_after_sleep(None).await;
}

/// One saved chat, so a phone can read it while a terminal card is waiting.
struct OneChat {
    chat: Arc<sovra_core::ChatThread>,
    /// How often every chat was read whole, or this one was.
    read_whole: AtomicU64,
}

impl OneChat {
    fn new(chat: sovra_core::ChatThread) -> Self {
        Self {
            chat: Arc::new(chat),
            read_whole: AtomicU64::new(0),
        }
    }
}

fn unused_memory<T>() -> Result<T, sovra_core::MemoryError> {
    Err(sovra_core::MemoryError::Backend(
        "not used by this test".into(),
    ))
}

#[async_trait::async_trait]
impl MemoryStore for OneChat {
    async fn health(&self) -> Result<(), sovra_core::MemoryError> {
        Ok(())
    }

    async fn memory_policy(&self) -> Result<sovra_core::MemoryPolicy, sovra_core::MemoryError> {
        Ok(sovra_core::MemoryPolicy {
            enabled: true,
            generation: 0,
        })
    }

    async fn set_memory_enabled(
        &self,
        _: bool,
    ) -> Result<sovra_core::MemoryPolicy, sovra_core::MemoryError> {
        unused_memory()
    }

    async fn enqueue_memory(
        &self,
        _: sovra_core::MemoryInput,
    ) -> Result<sovra_core::EpisodeId, sovra_core::MemoryError> {
        unused_memory()
    }

    async fn claim_memory(
        &self,
        _: sovra_core::Timestamp,
    ) -> Result<Option<sovra_core::MemoryClaim>, sovra_core::MemoryError> {
        unused_memory()
    }

    async fn save_memory_extraction(
        &self,
        _: &sovra_core::MemoryClaim,
        _: &sovra_core::MemoryExtractedChunk,
        _: sovra_core::Timestamp,
    ) -> Result<(), sovra_core::MemoryError> {
        unused_memory()
    }

    async fn complete_memory(
        &self,
        _: &sovra_core::MemoryClaim,
        _: Vec<sovra_core::MemoryCandidate>,
        _: &str,
        _: sovra_core::Timestamp,
    ) -> Result<Vec<sovra_core::FactId>, sovra_core::MemoryError> {
        unused_memory()
    }

    async fn fail_memory(
        &self,
        _: &sovra_core::MemoryClaim,
        _: &str,
        _: sovra_core::Timestamp,
    ) -> Result<(), sovra_core::MemoryError> {
        unused_memory()
    }

    async fn memory_job(
        &self,
        _: &sovra_core::EpisodeId,
    ) -> Result<sovra_core::MemoryJob, sovra_core::MemoryError> {
        unused_memory()
    }

    async fn record_episode(
        &self,
        _: sovra_core::NewEpisode,
    ) -> Result<sovra_core::EpisodeId, sovra_core::MemoryError> {
        unused_memory()
    }

    async fn episode(
        &self,
        _: &sovra_core::EpisodeId,
    ) -> Result<sovra_core::Episode, sovra_core::MemoryError> {
        unused_memory()
    }

    async fn recent_episodes(
        &self,
        _: &str,
        _: usize,
    ) -> Result<Vec<sovra_core::Episode>, sovra_core::MemoryError> {
        unused_memory()
    }

    async fn save_fact(
        &self,
        _: sovra_core::NewFact,
    ) -> Result<sovra_core::FactId, sovra_core::MemoryError> {
        unused_memory()
    }

    async fn invalidate_fact(
        &self,
        _: &sovra_core::FactId,
        _: sovra_core::Timestamp,
    ) -> Result<(), sovra_core::MemoryError> {
        unused_memory()
    }

    async fn recall(
        &self,
        _: sovra_core::RecallQuery,
    ) -> Result<Vec<sovra_core::RecalledFact>, sovra_core::MemoryError> {
        Ok(Vec::new())
    }

    async fn list_chat_threads(
        &self,
        limit: usize,
    ) -> Result<Vec<sovra_core::chat_history::ChatThread>, sovra_core::MemoryError> {
        self.read_whole.fetch_add(1, Ordering::SeqCst);
        let chat = sovra_core::ChatThread::clone(&self.chat);
        Ok(vec![chat].into_iter().take(limit).collect())
    }

    async fn chat_summaries(
        &self,
        limit: usize,
    ) -> Result<Arc<[sovra_core::ChatSummary]>, sovra_core::MemoryError> {
        let chats = std::iter::once(sovra_core::ChatSummary::of(&self.chat));
        Ok(chats.take(limit).collect())
    }

    async fn shared_chat_thread(
        &self,
        session: &str,
    ) -> Result<Option<Arc<sovra_core::ChatThread>>, sovra_core::MemoryError> {
        Ok((self.chat.id == session).then(|| Arc::clone(&self.chat)))
    }
}

/// A phone looks every few seconds, so its looks must take the way that reads nothing
/// again, through the store that is there while Sovra is open and gone while it is locked.
#[tokio::test]
async fn a_look_of_a_phone_reads_no_chat_whole() {
    let mut chat = sovra_core::ChatThread::new("chat-1", sovra_core::Timestamp(1));
    chat.title = "Notes".into();
    let line = sovra_core::ChatMessage::user("m1", "Hello", "10:00");
    chat.messages.push(line);
    let expected = [
        data::chats(std::slice::from_ref(&chat), Some(10), None),
        data::messages(&chat, None, None, &[]),
    ];
    let saved = Arc::new(OneChat::new(chat));
    let store = crate::SwitchableMemoryStore::new(saved.clone());
    let mut records = RemoteData::none();
    records.memory = Some(Arc::new(store.clone()));
    let looks = || {
        let open = DataQuery::Messages {
            chat: "chat-1".into(),
            before: None,
            limit: None,
        };
        [DataQuery::Chats { limit: Some(10) }, open]
    };
    for (query, value) in looks().into_iter().zip(expected) {
        let answer = records.clone().answer(query).await;
        assert_eq!(answer, RemoteResponse::Result { value });
    }
    assert_eq!(saved.read_whole.load(Ordering::SeqCst), 0);

    store.unmount().await;
    for query in looks() {
        assert_eq!(
            records.clone().answer(query).await,
            failure(
                ErrorCode::StorageUnavailable,
                "memory store unavailable: Sovra is locked."
            )
        );
    }
}

struct AllowDesk {
    dir: PathBuf,
    /// Phone-control files. Dropped with the desk so the actor's directory is removed.
    storage: Fixture,
    terminal: crate::terminal::TerminalRuntime,
    terminal_events: Receiver<Event>,
    remote: RemoteRuntime,
    remote_events: Receiver<Event>,
    endpoint: Arc<Endpoint>,
    phone: Phone,
    generation: DeviceId,
    session: DeviceId,
    sequence: u32,
}

impl Drop for AllowDesk {
    fn drop(&mut self) {
        self.terminal_events.close();
        self.remote_events.close();
        // Keep the actor and the phone store until the desk itself is dropped.
        let _ = (&self.remote, &self.storage);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl AllowDesk {
    async fn open() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sovra-phone-allow-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let (terminal_tx, terminal_events) = async_channel::unbounded();
        let terminal = crate::terminal::TerminalRuntime::start(
            Some(crate::terminal::TerminalConfig {
                settings_path: dir.join("terminal.json"),
                working_dir: dir.clone(),
                login_shell: None,
                search_path: std::env::var_os("PATH"),
                use_login_env: false,
            }),
            terminal_tx,
            &tokio::runtime::Handle::current(),
        )
        .await;
        match terminal_event(&terminal_events).await {
            sovra_core::terminal::TerminalEvent::Ready { .. } => {}
            other => panic!("expected the terminal to be ready, got {other:?}"),
        }
        let mut thread =
            sovra_core::chat_history::ChatThread::new("chat-1", sovra_core::Timestamp(1));
        thread.title = "Notes".into();
        let mut records = RemoteData::none();
        records.memory = Some(Arc::new(OneChat::new(thread)));
        records.approvals = terminal.phone_bridge();
        let storage = Fixture::new();
        let (config, endpoints) = storage.config();
        // `config` owns its copy of the directory. `storage` stays so the files are removed.
        let (remote_tx, remote_events) = async_channel::unbounded();
        let remote = RemoteRuntime::start(
            Some(config),
            remote_tx,
            &tokio::runtime::Handle::current(),
            records,
        );
        remote.send(RemoteCommand::Start);
        let endpoint = tokio::time::timeout(Duration::from_secs(20), endpoints.recv())
            .await
            .expect("the phone listener opened")
            .expect("endpoint");
        let invitation = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let RemoteEvent::State(state) = remote_event(&remote_events).await
                    && let Some(invitation) = state.invitation
                {
                    return invitation;
                }
            }
        })
        .await
        .expect("a pairing code");
        let phone = endpoint.phone(DeviceId([4; 32])).await;
        assert_eq!(
            phone
                .call(RemoteOperation::Pair {
                    secret: invitation.secret,
                    name: "Allow phone".into(),
                })
                .await,
            RemoteResponse::Paired {}
        );
        let RemoteResponse::Ready {
            generation,
            session,
            ..
        } = phone.call(RemoteOperation::Hello {}).await
        else {
            panic!("the paired phone was not ready");
        };
        Self {
            dir,
            storage,
            terminal,
            terminal_events,
            remote,
            remote_events,
            endpoint,
            phone,
            generation,
            session,
            sequence: 0,
        }
    }

    fn spawn(
        &self,
        command: &str,
        description: &str,
    ) -> JoinHandle<sovra_core::terminal::TerminalOutcome> {
        let access = self
            .terminal
            .access("chat", false)
            .expect("terminal enabled");
        let request = sovra_core::terminal::TerminalRequest {
            session_id: "chat-1".into(),
            call_id: "call_0".into(),
            command: command.into(),
            description: description.into(),
            timeout_secs: 10,
            working_dir: None,
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "the test drives the tool future the assistant would"
        )]
        tokio::spawn(async move { access.run(request).await })
    }

    async fn awaiting(&self) -> sovra_core::terminal::TerminalCall {
        loop {
            if let sovra_core::terminal::TerminalEvent::Call(call) =
                terminal_event(&self.terminal_events).await
                && call.status == sovra_core::terminal::CallStatus::AwaitingApproval
            {
                return call;
            }
        }
    }

    async fn read(&mut self) -> serde_json::Value {
        self.sequence += 1;
        let RemoteResponse::Result { value } = self
            .phone
            .call(RemoteOperation::Data {
                generation: self.generation,
                session: self.session,
                sequence: self.sequence,
                query: DataQuery::Messages {
                    chat: "chat-1".into(),
                    before: None,
                    limit: None,
                },
            })
            .await
        else {
            panic!("the phone could not read the chat");
        };
        value
    }

    async fn choose(&mut self, id: &str, chat: &str, choice: &str) -> bool {
        self.sequence += 1;
        let RemoteResponse::Result { value } = self
            .phone
            .call(RemoteOperation::Data {
                generation: self.generation,
                session: self.session,
                sequence: self.sequence,
                query: DataQuery::Approval {
                    chat: chat.into(),
                    id: id.into(),
                    choice: choice.into(),
                },
            })
            .await
        else {
            panic!("the phone could not answer the card");
        };
        value["applied"].as_bool().expect("applied")
    }
}

async fn terminal_event(events: &Receiver<Event>) -> sovra_core::terminal::TerminalEvent {
    let event = tokio::time::timeout(Duration::from_secs(20), events.recv())
        .await
        .expect("a terminal event in time")
        .expect("the terminal channel stays open");
    match event {
        Event::Terminal(event) => event,
        other => panic!("unexpected event {other:?}"),
    }
}

async fn remote_event(events: &Receiver<Event>) -> RemoteEvent {
    loop {
        if let Event::RemoteControl(event) =
            events.recv().await.expect("the phone channel stays open")
        {
            return *event;
        }
    }
}

async fn finished(
    task: JoinHandle<sovra_core::terminal::TerminalOutcome>,
) -> sovra_core::terminal::TerminalOutcome {
    tokio::time::timeout(Duration::from_secs(30), task)
        .await
        .expect("the command finished in time")
        .expect("the command task ran")
}

fn choice_labels(prompt: &serde_json::Value) -> Vec<&str> {
    prompt["choices"]
        .as_array()
        .expect("choices")
        .iter()
        .map(|choice| choice["label"].as_str().expect("label"))
        .collect()
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn a_phone_answers_the_waiting_chat_card() {
    use sovra_core::terminal::{
        APPROVAL_WAIT_SECS, AllowRule, CHOICE_ALLOW_ONCE, CHOICE_ALWAYS_ALLOW, CHOICE_DENY,
        CallStatus, TerminalOutcome,
    };
    let mut desk = AllowDesk::open().await;
    let once = desk.spawn("touch once.txt", "Create the marker file");
    let once_card = desk.awaiting().await;
    let page = desk.read().await;
    let prompt = &page["approvals"][0];
    assert_eq!(prompt["id"], once_card.call_id);
    assert_eq!(prompt["command"], "touch once.txt");
    assert_eq!(prompt["reason"], "Create the marker file");
    assert_eq!(
        choice_labels(prompt),
        ["Allow once", "Always allow “touch”", "Don't allow"]
    );
    assert!(
        !desk
            .choose(&once_card.call_id, "other-chat", CHOICE_ALLOW_ONCE)
            .await,
        "another chat cannot answer this card"
    );
    assert!(
        !desk
            .choose("someone-else", "chat-1", CHOICE_ALLOW_ONCE)
            .await
    );
    assert!(
        desk.choose(&once_card.call_id, "chat-1", CHOICE_ALLOW_ONCE)
            .await
    );
    let once_result = finished(once).await;
    assert!(
        matches!(
            once_result,
            TerminalOutcome::Ran {
                status: CallStatus::Finished {
                    exit_code: Some(0),
                    ..
                },
                ..
            }
        ),
        "{once_result:?}"
    );
    assert!(desk.dir.join("once.txt").is_file());
    assert!(
        !desk
            .choose(&once_card.call_id, "chat-1", CHOICE_ALLOW_ONCE)
            .await
    );
    assert_eq!(desk.read().await["approvals"], serde_json::json!([]));

    let again = desk.spawn("touch twice.txt", "Create another marker");
    let again_card = desk.awaiting().await;
    assert_eq!(
        again_card.prompt.suggested_rules,
        [AllowRule::new(vec!["touch".into()]).expect("rule")]
    );
    // Allow once did not save the rule: this command still asks. Decline it so the
    // next card is the only one waiting.
    assert!(
        desk.choose(&again_card.call_id, "chat-1", CHOICE_DENY)
            .await
    );
    assert_eq!(
        finished(again).await,
        TerminalOutcome::NotRun(CallStatus::Declined)
    );
    assert!(!desk.dir.join("twice.txt").exists());

    let always = desk.spawn("mkdir -p kept", "Make a folder");
    let always_card = desk.awaiting().await;
    let always_page = desk.read().await;
    assert_eq!(
        choice_labels(&always_page["approvals"][0]),
        ["Allow once", "Always allow “mkdir”", "Don't allow"]
    );
    assert!(
        desk.choose(&always_card.call_id, "chat-1", CHOICE_ALWAYS_ALLOW)
            .await
    );
    assert!(matches!(
        finished(always).await,
        TerminalOutcome::Ran {
            status: CallStatus::Finished {
                exit_code: Some(0),
                ..
            },
            ..
        }
    ));
    assert!(desk.dir.join("kept").is_dir());
    let saved = std::fs::read_to_string(desk.dir.join("terminal.json")).expect("rules saved");
    let saved: serde_json::Value = serde_json::from_str(&saved).expect("json");
    assert_eq!(saved["policy"]["rules"][0]["words"][0], "mkdir");
    let remembered = desk.spawn("mkdir -p kept-again", "Make another folder");
    let running = loop {
        if let sovra_core::terminal::TerminalEvent::Call(call) =
            terminal_event(&desk.terminal_events).await
            && call.command == "mkdir -p kept-again"
        {
            break call;
        }
    };
    assert_ne!(running.status, CallStatus::AwaitingApproval);
    assert!(matches!(
        finished(remembered).await,
        TerminalOutcome::Ran { .. }
    ));

    let refused = desk.spawn("rm refused.txt", "Remove the notes");
    let refused_card = desk.awaiting().await;
    let refused_page = desk.read().await;
    assert_eq!(refused_page["approvals"][0]["command"], "rm refused.txt");
    assert_eq!(refused_page["approvals"][0]["reason"], "Remove the notes");
    assert_eq!(
        choice_labels(&refused_page["approvals"][0]),
        ["Allow once", "Don't allow"]
    );
    assert!(
        !desk
            .choose(&refused_card.call_id, "chat-1", CHOICE_ALWAYS_ALLOW)
            .await,
        "Always allow is not on this card"
    );
    assert_eq!(
        desk.read().await["approvals"][0]["id"],
        refused_card.call_id
    );
    assert!(
        desk.choose(&refused_card.call_id, "chat-1", CHOICE_DENY)
            .await
    );
    assert_eq!(
        finished(refused).await,
        TerminalOutcome::NotRun(CallStatus::Declined)
    );
    assert!(
        !desk
            .choose(&refused_card.call_id, "chat-1", CHOICE_DENY)
            .await
    );
    assert!(!desk.dir.join("refused.txt").exists());

    let expired = desk.spawn("touch expired.txt", "Create the late marker");
    let expired_card = desk.awaiting().await;
    assert_eq!(
        desk.read().await["approvals"][0]["id"],
        expired_card.call_id
    );
    // The ten-minute wait is unchanged. Advance the clock only after the card is waiting.
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(APPROVAL_WAIT_SECS + 1)).await;
    tokio::time::resume();
    assert_eq!(
        finished(expired).await,
        TerminalOutcome::NotRun(CallStatus::Expired)
    );
    assert!(!desk.dir.join("expired.txt").exists());
    let phone = desk.endpoint.phone(DeviceId([4; 32])).await;
    let RemoteResponse::Ready {
        generation,
        session,
        ..
    } = phone.call(RemoteOperation::Hello {}).await
    else {
        panic!("the phone reconnected after the wait");
    };
    desk.phone = phone;
    desk.generation = generation;
    desk.session = session;
    desk.sequence = 0;
    assert!(
        !desk
            .choose(&expired_card.call_id, "chat-1", CHOICE_ALLOW_ONCE)
            .await
    );
    assert_eq!(desk.read().await["approvals"], serde_json::json!([]));
}

#[tokio::test]
async fn restarted_computer_reuses_the_port_without_restoring_a_relay_or_network_address() {
    let fixture = Fixture::new();
    let (client, endpoints, _, _) = fixture.listen(Some("https://relay.example./".into()));
    state(&client).await;
    send(&client, RemoteCommand::Start);
    let invitation = state(&client).await.invitation.unwrap();
    let endpoint = endpoints.recv().await.unwrap();
    let phone = endpoint.phone(DeviceId([4; 32])).await;
    assert_eq!(
        phone
            .call(RemoteOperation::Pair {
                secret: invitation.secret,
                name: "Work phone".into(),
            })
            .await,
        RemoteResponse::Paired {}
    );
    assert_eq!(state(&client).await.phones.len(), 1);
    stop(&client, &fixture).await;

    // The fixture returns the bind hint it received, or a fresh address if none.
    let (client, endpoints, _, _) = fixture.listen(None);
    assert!(state(&client).await.generation.is_some());
    let restored = endpoints.recv().await.unwrap();
    assert_eq!(restored.address.addrs, ["0.0.0.0:40000"]);
    assert_eq!(restored.address.relay, None);
    assert_eq!(restored.address.device, endpoint.address.device);
    stop(&client, &fixture).await;
}

#[tokio::test]
async fn paired_phone_meetings_respect_revisions_and_link_to_the_desktop_board() {
    use sovra_core::artifacts::{
        ArtifactCommand, ArtifactDraft, ArtifactEvent, ArtifactKind, ArtifactSource,
    };
    use sovra_core::projects::{ProjectCommand, ProjectEvent};
    let fixture = Fixture::new();
    let (client, endpoints) = fixture.start();
    state(&client).await;
    send(&client, RemoteCommand::Start);
    let invitation = state(&client).await.invitation.unwrap();
    let endpoint = endpoints.recv().await.unwrap();
    let phone = endpoint.phone(DeviceId([6; 32])).await;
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
    let data = |sequence, query| RemoteOperation::Data {
        generation,
        session,
        sequence,
        query,
    };
    let events = client.events();
    let changed = || async {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Event::Projects(ProjectEvent::Changed(p)) = events.recv().await.unwrap() {
                    return p;
                }
            }
        })
        .await
        .unwrap()
    };
    client
        .send(Command::Projects(ProjectCommand::Create {
            id: "test".into(),
            name: "Test".into(),
            chat: None,
        }))
        .unwrap();
    changed().await;
    let RemoteResponse::Result { value } = phone.call(data(1, DataQuery::MeetingProjects {})).await
    else {
        panic!("project list")
    };
    assert_eq!(value["projects"][0]["id"], "test");
    let write = |title: &str| DataQuery::SaveMeeting {
        project: "test".into(),
        id: "meeting-1".into(),
        title: title.into(),
        notes: "Action: Call Malik".into(),
        revision: 0,
        add_actions: true,
        board_id: None,
    };
    let RemoteResponse::Result { value } = phone.call(data(2, write("Weekly"))).await else {
        panic!("save meeting")
    };
    assert_eq!(value["added"], 1);
    assert_eq!(changed().await.board.cards[0].title, "Call Malik");
    let RemoteResponse::Result { value } = phone.call(data(3, write("Weekly"))).await else {
        panic!("safe retry")
    };
    assert_eq!(value["added"], 0);
    assert!(matches!(
        phone.call(data(4, write("Conflicting"))).await,
        RemoteResponse::Error {
            code: ErrorCode::StaleObservation,
            ..
        }
    ));
    let RemoteResponse::Result { value } = phone
        .call(data(
            5,
            DataQuery::Meetings {
                project: "test".into(),
            },
        ))
        .await
    else {
        panic!("meetings")
    };
    assert_eq!(value["meetings"][0]["title"], "Weekly");
    assert!(!value.to_string().contains("Malik"));
    let RemoteResponse::Result { value } = phone
        .call(data(
            6,
            DataQuery::Meeting {
                project: "test".into(),
                id: "meeting-1".into(),
            },
        ))
        .await
    else {
        panic!("meeting")
    };
    assert_eq!(value["meeting"]["actions"][0]["card_id"], 1);
    assert_eq!(value["meeting"]["actions"][0]["column"], "to_do");
    let list = || DataQuery::Library {
        project: Some("test".into()),
        filter: None,
        query: None,
        offset: 0,
    };
    let RemoteResponse::Result { value } = phone.call(data(7, list())).await else {
        panic!("library")
    };
    let revision = value["projects"][0]["revision"].as_u64().unwrap();
    let meeting = &value["items"][0];
    assert_eq!(meeting["title"], "Weekly");
    assert_eq!(meeting["kind"], "meeting");
    assert!(!value.to_string().contains("Malik"));
    let read = |kind: &str, id: &str, updated_at_ms: i64| DataQuery::LibraryItem {
        project: Some("test".into()),
        item_kind: kind.into(),
        id: id.into(),
        updated_at_ms,
        offset: 0,
    };
    let RemoteResponse::Result { value } = phone
        .call(data(
            8,
            read(
                "meeting",
                "meeting-1",
                meeting["updated_at_ms"].as_i64().unwrap(),
            ),
        ))
        .await
    else {
        panic!("meeting preview")
    };
    assert_eq!(value["text"], "Action: Call Malik");
    client
        .send(Command::Artifacts(ArtifactCommand::Save(ArtifactDraft {
            title: "Plan".into(),
            content: "Budget".into(),
            language: String::new(),
            source: ArtifactSource::default(),
            kind: ArtifactKind::Document,
        })))
        .unwrap();
    let item = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Event::Artifacts(ArtifactEvent::Saved(a)) = events.recv().await.unwrap() {
                break a;
            }
        }
    })
    .await
    .unwrap();
    let saved = || read("saved", &item.id, item.updated_at.0);
    assert!(matches!(
        phone.call(data(9, saved())).await,
        RemoteResponse::Error { .. }
    ));
    let link = |revision, linked| DataQuery::LibraryLink {
        project: "test".into(),
        id: item.id.clone(),
        revision,
        linked,
        updated_at_ms: item.updated_at.0,
    };
    let RemoteResponse::Result { value } = phone.call(data(10, link(revision, true))).await else {
        panic!("link")
    };
    let new_revision = value["revision"].as_u64().unwrap();
    assert!(new_revision > revision);
    assert!(changed().await.artifact_ids.contains(&item.id));
    let RemoteResponse::Result { value } = phone.call(data(11, saved())).await else {
        panic!("read")
    };
    assert_eq!(value["text"], "Budget");
    assert!(matches!(
        phone.call(data(12, link(revision, false))).await,
        RemoteResponse::Error {
            code: ErrorCode::StaleObservation,
            ..
        }
    ));
    // Stale document updated_at_ms must also map to StaleObservation.
    let stale_doc = phone
        .call(data(
            13,
            DataQuery::LibraryLink {
                project: "test".into(),
                id: item.id.clone(),
                revision: new_revision,
                linked: false,
                updated_at_ms: item.updated_at.0 + 1,
            },
        ))
        .await;
    assert!(
        matches!(
            stale_doc,
            RemoteResponse::Error {
                code: ErrorCode::StaleObservation,
                ..
            }
        ),
        "expected StaleObservation, got {stale_doc:?}"
    );
    let RemoteResponse::Result { value } = phone.call(data(14, list())).await else {
        panic!("list linked")
    };
    assert_eq!(value["items"].as_array().unwrap().len(), 2);
    assert!(matches!(
        phone.call(data(15, link(new_revision, false))).await,
        RemoteResponse::Result { .. }
    ));
    assert_eq!(changed().await.artifact_ids.len(), 0);
    assert!(matches!(
        phone.call(data(16, saved())).await,
        RemoteResponse::Error { .. }
    ));
    let RemoteResponse::Result { value } = phone
        .call(data(
            17,
            DataQuery::ProjectChats {
                project: "test".into(),
            },
        ))
        .await
    else {
        panic!("chat list")
    };
    assert_eq!(value["chats"], serde_json::json!([]));

    stop(&client, &fixture).await;
}

#[tokio::test]
async fn connector_queries_require_matching_enabled_skill_and_stay_idempotent() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&calls);
    let hub = connectors::ConnectorHub::new().with_installer(move |id| {
        seen.lock().unwrap().push(id);
        Ok(())
    });
    let mut records = RemoteData::none();
    records.connectors = Some(hub);

    // Mismatched connector/skill pairs are rejected before touching any connector.
    let mismatch = records
        .clone()
        .answer(DataQuery::InstallConnector {
            connector: "chrome".into(),
            skill: "groups".into(),
        })
        .await;
    assert!(matches!(
        mismatch,
        RemoteResponse::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));
    let unknown_skill = records
        .clone()
        .answer(DataQuery::ConnectorStatus {
            connector: "chrome".into(),
            skill: "not-a-skill".into(),
        })
        .await;
    assert!(matches!(
        unknown_skill,
        RemoteResponse::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));
    assert!(calls.lock().unwrap().is_empty());

    // Valid skill+connector pair starts installation once and stays idempotent while in flight.
    let RemoteResponse::Result { value } = records
        .clone()
        .answer(DataQuery::InstallConnector {
            connector: "chrome".into(),
            skill: "browse-the-web".into(),
        })
        .await
    else {
        panic!("expected install result");
    };
    assert_eq!(value["connector"]["id"], "chrome");
    assert_eq!(value["connector"]["skill"], "browse-the-web");
    assert_eq!(value["connector"]["phase"], "installing");

    let RemoteResponse::Result { value: repeat } = records
        .answer(DataQuery::InstallConnector {
            connector: "chrome".into(),
            skill: "browse-the-web".into(),
        })
        .await
    else {
        panic!("expected repeat result");
    };
    assert_eq!(repeat["connector"]["phase"], "installing");
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        &[sovra_core::skills::ConnectorId::Chrome]
    );
}

#[tokio::test(start_paused = true)]
async fn pre_hello_connections_expire_after_ten_seconds_while_established_stay_open() {
    let generation = DeviceId([1; 32]);
    let (sender_idle, requests_idle) = async_channel::bounded(1);
    let (messages_idle, actor_idle) = async_channel::bounded(2);
    let idle_worker = tokio::runtime::Handle::current().spawn(worker::serve(
        1,
        generation,
        Box::new(Handshake(Arc::new(Connection {
            peer: DeviceId([3; 32]),
            requests: requests_idle,
        }))),
        messages_idle,
    ));
    assert!(matches!(
        actor_idle.recv().await.unwrap(),
        WorkerMessage::Connected { .. }
    ));
    tokio::time::advance(PRE_HELLO_TIMEOUT + Duration::from_secs(1)).await;
    idle_worker.await.unwrap();
    assert!(
        sender_idle.is_closed(),
        "silent pre-Hello connection expired"
    );

    let (sender_ok, requests_ok) = async_channel::bounded(1);
    let phone = Phone(sender_ok);
    let (messages_ok, actor_ok) = async_channel::bounded(2);
    let ok_worker = tokio::runtime::Handle::current().spawn(worker::serve(
        2,
        generation,
        Box::new(Handshake(Arc::new(Connection {
            peer: DeviceId([4; 32]),
            requests: requests_ok,
        }))),
        messages_ok,
    ));
    assert!(matches!(
        actor_ok.recv().await.unwrap(),
        WorkerMessage::Connected { .. }
    ));
    let hello = async {
        let WorkerMessage::Request { reply, .. } = actor_ok.recv().await.unwrap() else {
            panic!("expected hello");
        };
        reply
            .send(RemoteResponse::Ready {
                computer_name: None,
                version: PROTOCOL_VERSION,
                generation,
                session: DeviceId([5; 32]),
                max_request_bytes: MAX_REQUEST_BYTES,
                max_response_bytes: MAX_RESPONSE_BYTES,
                address: PeerAddress {
                    device: DeviceId([7; 32]),
                    relay: None,
                    addrs: Vec::new(),
                },
                features: Vec::new(),
            })
            .unwrap();
    };
    let (_, ()) = tokio::join!(phone.call(RemoteOperation::Hello {}), hello);
    tokio::time::advance(PRE_HELLO_TIMEOUT + Duration::from_secs(5)).await;
    assert!(
        !ok_worker.is_finished(),
        "established connection stays open"
    );
    drop(phone);
    ok_worker.await.unwrap();
}

#[tokio::test]
async fn hello_closes_all_duplicate_connections_from_the_same_paired_phone() {
    let fixture = Fixture::new();
    let (config, endpoints) = fixture.config();
    let (events, _) = async_channel::unbounded();
    let mut actor = Actor::new(Some(config), events, RemoteData::none()).await;
    let peer = DeviceId([1; 32]);
    let other = DeviceId([2; 32]);
    actor.policy = RemoteAccess::restore(
        vec![
            sovra_core::remote_control::PairedPhone {
                device: peer,
                name: "Mine".into(),
            },
            sovra_core::remote_control::PairedPhone {
                device: other,
                name: "Other".into(),
            },
        ],
        true,
    )
    .unwrap();
    actor.command(RemoteCommand::Start).await;
    let _ep = endpoints.recv().await.unwrap();
    let generation = actor.state.generation.unwrap();
    let mut receivers = Vec::new();
    let mut phones = Vec::new();
    for (id, who) in [(1, peer), (2, peer), (3, peer), (4, other)] {
        let (phone, requests) = async_channel::bounded::<IncomingRequest>(1);
        phones.push(phone);
        let conn = Arc::new(Connection {
            peer: who,
            requests,
        });
        actor.live_connections.insert(id);
        actor.record_connection(generation, id, conn.clone());
        receivers.push(conn);
    }
    let response = actor.hello(3, peer).await;
    assert!(matches!(response, RemoteResponse::Ready { .. }));
    assert!(receivers[0].requests.is_closed(), "duplicate 1 closed");
    assert!(receivers[1].requests.is_closed(), "duplicate 2 closed");
    assert!(!receivers[2].requests.is_closed(), "active hello kept");
    assert!(!receivers[3].requests.is_closed(), "other phone untouched");
}

#[tokio::test]
async fn full_table_evicts_oldest_idle_non_controller_when_only_paired_connections_exist() {
    let (events, _) = async_channel::unbounded();
    let mut actor = Actor::new(None, events, RemoteData::none()).await;
    let paired = DeviceId([1; 32]);
    actor.policy = RemoteAccess::restore(
        vec![sovra_core::remote_control::PairedPhone {
            device: paired,
            name: "My phone".into(),
        }],
        true,
    )
    .unwrap();
    let base = Instant::now();
    let mut conns = Vec::new();
    let mut phones = Vec::new();
    for id in 1..=(MAX_CONNECTIONS as u64) {
        let (phone, requests) = async_channel::bounded::<IncomingRequest>(1);
        phones.push(phone);
        let conn = Arc::new(Connection {
            peer: paired,
            requests,
        });
        actor.connections.insert(id, conn.clone());
        // Connection 1 is the active controller (oldest activity); connection 2 is oldest non-controller.
        actor
            .last_activity
            .insert(id, base + Duration::from_secs(id));
        actor.tasks.spawn(std::future::pending());
        conns.push(conn);
    }
    actor.controller = Some(Controller {
        connection: 1,
        phone: paired,
        session: DeviceId([9; 32]),
        guard: SessionGuard::new(DeviceId([8; 32]), DeviceId([9; 32])),
        workspace: None,
    });
    actor.make_room();
    assert!(!conns[0].requests.is_closed(), "active controller stays");
    assert!(
        conns[1].requests.is_closed(),
        "oldest idle non-controller is evicted"
    );
    assert!(
        conns[2..].iter().all(|c| !c.requests.is_closed()),
        "only one connection evicted"
    );
}

#[tokio::test]
async fn failed_preserved_bind_clears_preserve_address_for_next_retry() {
    let fixture = Fixture::new();
    let seen = Arc::new(std::sync::Mutex::new(Vec::<Option<PeerAddress>>::new()));
    let seen_clone = Arc::clone(&seen);
    let attempts = Arc::new(AtomicU64::new(0));
    let attempts_clone = Arc::clone(&attempts);
    let config = RemoteConfig {
        directory: fixture.0.clone(),
        qr: Arc::new(|_| Vec::new()),
        transport: Arc::new(move |preserve| {
            let seen = Arc::clone(&seen_clone);
            let attempts = Arc::clone(&attempts_clone);
            Box::pin(async move {
                seen.lock().unwrap().push(preserve);
                let n = attempts.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    return Err("port in use".into());
                }
                let (sender, incoming) = async_channel::bounded(4);
                Ok(Arc::new(Endpoint {
                    incoming,
                    sender,
                    closed: AtomicBool::new(false),
                    address: PeerAddress {
                        device: DeviceId([7; 32]),
                        relay: None,
                        addrs: vec!["127.0.0.1:4567".into()],
                    },
                    online: std::sync::Mutex::new(None),
                    relay_health: std::sync::Mutex::new(None),
                    fingerprint: std::sync::Mutex::new(None),
                    notify_count: std::sync::atomic::AtomicUsize::new(0),
                }) as Arc<dyn RemoteEndpoint>)
            })
        }),
        clock: None,
        tick_every: None,
    };
    let (events, _) = async_channel::unbounded();
    let mut actor = Actor::new(Some(config), events, RemoteData::none()).await;
    let saved = PeerAddress {
        device: DeviceId([7; 32]),
        relay: Some("https://relay.example/".into()),
        addrs: vec!["127.0.0.1:9999".into()],
    };
    actor.preserve_address = Some(saved.clone());
    assert!(actor.enable().await.is_err());
    assert!(actor.preserve_address.is_none());
    assert!(actor.enable().await.is_ok());
    let seen = seen.lock().unwrap();
    assert_eq!(seen.as_slice(), &[Some(saved), None]);
}

#[tokio::test]
async fn fingerprint_change_partial_loss_zombie_activity_and_wake_follow_ups() {
    use sovra_core::remote_control::RelayHealth;
    let fixture = Fixture::new();
    let (config, endpoints) = fixture.config();
    let (events, _) = async_channel::unbounded();
    let mut actor = Actor::new(Some(config), events, RemoteData::none()).await;
    actor.policy = RemoteAccess::restore(
        vec![sovra_core::remote_control::PairedPhone {
            device: DeviceId([1; 32]),
            name: "My phone".into(),
        }],
        true,
    )
    .unwrap();
    actor.command(RemoteCommand::Start).await;
    let first = endpoints.recv().await.unwrap();
    *first.fingerprint.lock().unwrap() = Some(100);
    *first.relay_health.lock().unwrap() = Some(RelayHealth {
        total: 2,
        connected: 1,
        primary_connected: false,
    });
    let t0 = Instant::now();
    // Seed network check and change fingerprint after 3 s.
    actor.last_network_check = None;
    actor.check_network_change(t0).await;
    actor.cut_off_wait = MAX_CUT_OFF_RESTART;
    *first.fingerprint.lock().unwrap() = Some(200);
    actor
        .check_network_change(t0 + Duration::from_secs(2))
        .await;
    assert_eq!(first.notify_count.load(Ordering::SeqCst), 0);
    actor
        .check_network_change(t0 + Duration::from_secs(3))
        .await;
    assert_eq!(first.notify_count.load(Ordering::SeqCst), 1);
    assert_eq!(actor.cut_off_wait, FIRST_CUT_OFF_RESTART);

    // Partial relay loss (primary down, 1 of 2 up): notifies at 15 s, rebinds at 90 s.
    actor.restart_when_cut_off(t0).await;
    actor
        .restart_when_cut_off(t0 + Duration::from_secs(15))
        .await;
    assert_eq!(first.notify_count.load(Ordering::SeqCst), 2);
    assert!(!first.closed.load(Ordering::SeqCst));
    // A zombie connection silent for >30 s does not block the 90 s rebind.
    actor.live_connections.insert(99);
    actor.last_activity.insert(99, t0 + Duration::from_secs(10));
    actor
        .restart_when_cut_off(t0 + Duration::from_secs(90))
        .await;
    assert!(first.closed.load(Ordering::SeqCst));
    let second = endpoints.try_recv().expect("primary loss triggers rebind");

    // Wake follow-ups probe only while connected < total.
    *second.relay_health.lock().unwrap() = Some(RelayHealth {
        total: 2,
        connected: 1,
        primary_connected: true,
    });
    actor.wake_follow_ups = vec![t0 + Duration::from_secs(5), t0 + Duration::from_secs(15)];
    actor.run_wake_follow_ups(t0 + Duration::from_secs(5)).await;
    assert_eq!(second.notify_count.load(Ordering::SeqCst), 1);
    *second.relay_health.lock().unwrap() = Some(RelayHealth {
        total: 2,
        connected: 2,
        primary_connected: true,
    });
    actor
        .run_wake_follow_ups(t0 + Duration::from_secs(15))
        .await;
    assert_eq!(second.notify_count.load(Ordering::SeqCst), 1);
    assert_eq!(actor.wake_follow_ups, Vec::<Instant>::new());
}

#[tokio::test]
async fn generation_mismatch_reports_stale_session_only_while_keep_on_is_active() {
    let (events, _) = async_channel::unbounded();
    let mut actor = Actor::new(None, events, RemoteData::none()).await;
    assert!(matches!(
        actor.generation_stopped_failure(true),
        RemoteResponse::Error {
            code: ErrorCode::Disabled,
            ..
        }
    ));
    actor.policy = RemoteAccess::restore(
        vec![sovra_core::remote_control::PairedPhone {
            device: DeviceId([1; 32]),
            name: "My phone".into(),
        }],
        true,
    )
    .unwrap();
    assert!(matches!(
        actor.generation_stopped_failure(true),
        RemoteResponse::Error {
            code: ErrorCode::StaleSession,
            ..
        }
    ));
    assert!(matches!(
        actor.generation_stopped_failure(false),
        RemoteResponse::Error {
            code: ErrorCode::Disabled,
            ..
        }
    ));
    assert_eq!(MAX_CUT_OFF_RESTART, Duration::from_mins(2));
}

#[tokio::test]
async fn paired_phone_can_manage_multiple_project_boards_and_target_meetings() {
    use sovra_core::projects::{BoardColumn, ProjectCommand, ProjectEvent};
    use sovra_core::remote_control::PhoneBoardAction;

    let fixture = Fixture::new();
    let (client, endpoints) = fixture.start();
    state(&client).await;
    send(&client, RemoteCommand::Start);
    let invitation = state(&client).await.invitation.unwrap();
    let endpoint = endpoints.recv().await.unwrap();
    let phone = endpoint.phone(DeviceId([7; 32])).await;
    assert_eq!(
        phone
            .call(RemoteOperation::Pair {
                secret: invitation.secret,
                name: "Boards".into()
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
    let data = |sequence, query| RemoteOperation::Data {
        generation,
        session,
        sequence,
        query,
    };
    let events = client.events();
    let changed = || async {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Event::Projects(ProjectEvent::Changed(p)) = events.recv().await.unwrap() {
                    return p;
                }
            }
        })
        .await
        .unwrap()
    };
    client
        .send(Command::Projects(ProjectCommand::Create {
            id: "kitchen".into(),
            name: "Kitchen".into(),
            chat: None,
        }))
        .unwrap();
    changed().await;

    let RemoteResponse::Result { value } = phone
        .call(data(
            1,
            DataQuery::ProjectBoards {
                project: "kitchen".into(),
            },
        ))
        .await
    else {
        panic!("initial boards")
    };
    assert_eq!(value["boards"].as_array().unwrap().len(), 1);
    assert_eq!(value["boards"][0]["id"], "main");

    let RemoteResponse::Result { value } = phone
        .call(data(
            2,
            DataQuery::ProjectBoardMutate {
                project: "kitchen".into(),
                action: PhoneBoardAction::CreateBoard {
                    board_id: "design".into(),
                    name: "Design".into(),
                    color_index: 1,
                },
            },
        ))
        .await
    else {
        panic!("create board")
    };
    assert_eq!(value["boards"].as_array().unwrap().len(), 2);

    let RemoteResponse::Result { value } = phone
        .call(data(
            3,
            DataQuery::ProjectBoardMutate {
                project: "kitchen".into(),
                action: PhoneBoardAction::AddCard {
                    board_id: "main".into(),
                    revision: 0,
                    title: "Call Malik".into(),
                    details: "Ask about tiles".into(),
                    column: BoardColumn::ToDo,
                    reminder: None,
                },
            },
        ))
        .await
    else {
        panic!("add card")
    };
    assert_eq!(value["boards"][0]["cards"][0]["id"], 1);
    assert_eq!(value["boards"][0]["revision"], 1);

    let RemoteResponse::Result { value } = phone
        .call(data(
            4,
            DataQuery::ProjectBoardMutate {
                project: "kitchen".into(),
                action: PhoneBoardAction::EditCard {
                    board_id: "main".into(),
                    revision: 1,
                    card_id: 1,
                    title: "Call Malik today".into(),
                    details: "Confirm tile sample".into(),
                    reminder: None,
                },
            },
        ))
        .await
    else {
        panic!("edit card")
    };
    assert_eq!(value["boards"][0]["cards"][0]["title"], "Call Malik today");

    let RemoteResponse::Result { value } = phone
        .call(data(
            5,
            DataQuery::ProjectBoardMutate {
                project: "kitchen".into(),
                action: PhoneBoardAction::MoveCard {
                    board_id: "main".into(),
                    revision: 2,
                    card_id: 1,
                    column: BoardColumn::InProgress,
                },
            },
        ))
        .await
    else {
        panic!("move card column")
    };
    assert_eq!(value["boards"][0]["cards"][0]["column"], "in_progress");

    assert!(matches!(
        phone
            .call(data(
                6,
                DataQuery::ProjectBoardMutate {
                    project: "kitchen".into(),
                    action: PhoneBoardAction::MoveCard {
                        board_id: "main".into(),
                        revision: 0,
                        card_id: 1,
                        column: BoardColumn::Done,
                    },
                },
            ))
            .await,
        RemoteResponse::Error {
            code: ErrorCode::StaleObservation,
            ..
        }
    ));

    let RemoteResponse::Result { value } = phone
        .call(data(
            7,
            DataQuery::ProjectBoardMutate {
                project: "kitchen".into(),
                action: PhoneBoardAction::MoveCardToBoard {
                    from_board: "main".into(),
                    revision: 3,
                    card_id: 1,
                    to_board: "design".into(),
                    column: BoardColumn::Done,
                },
            },
        ))
        .await
    else {
        panic!("move card to board")
    };
    assert_eq!(value["boards"][0]["cards"].as_array().unwrap().len(), 0);
    assert_eq!(value["boards"][1]["cards"][0]["id"], 1);
    assert_eq!(value["boards"][1]["cards"][0]["column"], "done");

    let RemoteResponse::Result { value } = phone
        .call(data(
            8,
            DataQuery::SaveMeeting {
                project: "kitchen".into(),
                id: "visit-1".into(),
                revision: 0,
                title: "Site visit".into(),
                notes: "Action: Finalize lighting".into(),
                add_actions: true,
                board_id: Some("design".into()),
            },
        ))
        .await
    else {
        panic!("save meeting to board")
    };
    assert_eq!(value["added"], 1);
    assert_eq!(value["meeting"]["actions"][0]["board_id"], "design");
    assert_eq!(value["meeting"]["actions"][0]["board_name"], "Design");
    assert_eq!(value["boards"].as_array().unwrap().len(), 2);

    let RemoteResponse::Result { value } = phone
        .call(data(
            9,
            DataQuery::ProjectBoardMutate {
                project: "kitchen".into(),
                action: PhoneBoardAction::RenameBoard {
                    board_id: "design".into(),
                    name: "Visual Design".into(),
                    color_index: 2,
                },
            },
        ))
        .await
    else {
        panic!("rename board")
    };
    assert_eq!(value["boards"][1]["name"], "Visual Design");

    let RemoteResponse::Result { value } = phone
        .call(data(
            10,
            DataQuery::ProjectBoardMutate {
                project: "kitchen".into(),
                action: PhoneBoardAction::DeleteBoard {
                    board_id: "design".into(),
                },
            },
        ))
        .await
    else {
        panic!("delete board")
    };
    assert_eq!(value["boards"].as_array().unwrap().len(), 1);
    stop(&client, &fixture).await;
}
