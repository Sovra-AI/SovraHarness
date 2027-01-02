//! Three computers form a group and share knowledge through full runtimes.
//!
//! The network is an in-process loopback that implements the same `GroupTransport`
//! port as the iroh adapter, so every rule, signature check and runtime path runs
//! for real while delivery stays deterministic (and computers can be "switched off").

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha2::{Digest as _, Sha256};
use sovra_core::group::{
    DetailStatus, DeviceId, GroupCommand, GroupEvent, GroupRecord, GroupState, GroupStore,
    GroupStoreError, GroupTransport, PeerAddress, PeerHandler, PeerRequest, PeerResponse, Role,
    SharedArtifact, SharedDetail, Signature, SignatureVerifier, Spawn, TransportError,
};
use sovra_core::training::{
    Architecture, BYTE_MODEL_PARAMETERS, BaseModel, HardwareInfo, MetricPoint, ModelFacts,
    ModelHeader, TrainingCommand, TrainingEngine, TrainingError, TrainingEvent,
    TrainingPeerRequest, TrainingPeerResponse, TrainingPhase, TrainingPlan, TrainingPlanSummary,
    TrainingProgress, TrainingRecipe, TrainingResult, TrainingSession, TrainingState, TrainingTask,
    encode_model, encode_parameters, inspect_model,
};
use sovra_core::{AgentConfig, Command, Event};
use sovra_runtime::{Client, GroupServices, RuntimeServices, TrainingConfig};

const WAIT: Duration = Duration::from_secs(10);
/// For one step that moves megabytes between computers over several rounds. On a
/// busy CI runner, three times slower than usual, that step alone has outrun `WAIT`.
const BULK_WAIT: Duration = Duration::from_secs(60);

fn fake_signature(device: &DeviceId, message: &[u8]) -> Signature {
    let first: [u8; 32] =
        Sha256::digest([b"sig".as_slice(), device.as_bytes(), message].concat()).into();
    let second: [u8; 32] = Sha256::digest(first).into();
    let mut bytes = [0u8; 64];
    bytes[..32].copy_from_slice(&first);
    bytes[32..].copy_from_slice(&second);
    Signature(bytes)
}

struct FakeVerifier;

impl SignatureVerifier for FakeVerifier {
    fn verify(&self, signer: &DeviceId, message: &[u8], signature: &Signature) -> bool {
        fake_signature(signer, message) == *signature
    }
}

/// Every computer's handler, plus which computers are switched off.
#[derive(Default)]
struct Network {
    handlers: Mutex<BTreeMap<DeviceId, Arc<dyn PeerHandler>>>,
    off: Mutex<BTreeSet<DeviceId>>,
    /// Computers showing a same-room code, with its hint.
    pairing: Mutex<BTreeMap<DeviceId, u8>>,
    no_discovery: bool,
    /// Broadcast subscribers: who joined which topic, and where to deliver.
    gossip: Mutex<BTreeMap<DeviceId, Subscriber>>,
    deduplicate_gossip: bool,
    audit_visible_prefix: Mutex<Option<u64>>,
    completed_checkpoints: Mutex<BTreeSet<(DeviceId, u64)>>,
    delivered_gossip: Mutex<BTreeSet<GossipDelivery>>,
    /// While set, pushes of shared items wait here, like a large document
    /// crawling through a relay.
    slow_pushes: Mutex<Option<Arc<tokio::sync::Semaphore>>>,
    /// While set, the next "you are in" answer to a join is lost on the way:
    /// the inviting computer has let the joiner in, and the joiner never hears.
    lose_next_joined: std::sync::atomic::AtomicBool,
    /// Computers running a Sovra from before the short "do we hold the same?"
    /// question: they cannot read it, as on the real wire.
    older: Mutex<BTreeSet<DeviceId>>,
    /// How many of each catch-up question every computer was sent:
    /// (short questions, full lists).
    catch_ups: Mutex<BTreeMap<DeviceId, (usize, usize)>>,
    /// Every question that left a computer for another: from, to and the words.
    asked: Mutex<Vec<(DeviceId, DeviceId, String)>>,
}

/// Recipient, topic and content hash, matching content-based gossip suppression.
type GossipDelivery = (DeviceId, [u8; 32], [u8; 32]);

/// One computer's broadcast subscription: topic, handler and its spawner.
type Subscriber = ([u8; 32], Arc<dyn sovra_core::group::GossipHandler>, Spawn);

struct LoopTransport {
    me: DeviceId,
    net: Arc<Network>,
    closed: tokio::sync::Notify,
    cipher: Arc<FakeCipher>,
}

/// Deterministic stand-in for lane encryption: only the named computer opens a seal,
/// and content opens only with its key and associated data. Not cryptography.
struct FakeCipher {
    me: DeviceId,
    next: std::sync::atomic::AtomicU64,
}

/// A repeating pad from the key and place: cheap, and wrong with any other key.
fn stream(key: &[u8], aad: &[u8], len: usize) -> Vec<u8> {
    let pad = Sha256::digest([key, aad].concat());
    pad.iter().copied().cycle().take(len).collect()
}

impl sovra_core::group::GroupCipher for FakeCipher {
    fn seal_for(&self, device: &DeviceId, plaintext: &[u8]) -> Option<Vec<u8>> {
        let mut out = device.as_bytes().to_vec();
        out.extend(
            plaintext
                .iter()
                .zip(stream(device.as_bytes(), b"seal", plaintext.len()))
                .map(|(a, b)| a ^ b),
        );
        Some(out)
    }
    fn open_sealed(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        let (to, body) = sealed.split_at_checked(32)?;
        (to == self.me.as_bytes()).then(|| {
            body.iter()
                .zip(stream(to, b"seal", body.len()))
                .map(|(a, b)| a ^ b)
                .collect()
        })
    }
    fn encrypt(&self, key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> Option<Vec<u8>> {
        let mut out: Vec<u8> = Sha256::digest([key.as_slice(), aad, plaintext].concat()).to_vec();
        out.extend(
            plaintext
                .iter()
                .zip(stream(key, aad, plaintext.len()))
                .map(|(a, b)| a ^ b),
        );
        Some(out)
    }
    fn decrypt(&self, key: &[u8; 32], aad: &[u8], ciphertext: &[u8]) -> Option<Vec<u8>> {
        let (tag, body) = ciphertext.split_at_checked(32)?;
        let plaintext: Vec<u8> = body
            .iter()
            .zip(stream(key, aad, body.len()))
            .map(|(a, b)| a ^ b)
            .collect();
        (Sha256::digest([key.as_slice(), aad, &plaintext].concat()).as_slice() == tag)
            .then_some(plaintext)
    }
    fn random_key(&self) -> Option<[u8; 32]> {
        let n = self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(Sha256::digest([self.me.as_bytes().as_slice(), &n.to_le_bytes()].concat()).into())
    }
}

#[async_trait::async_trait]
impl GroupTransport for LoopTransport {
    async fn gossip_join(
        &self,
        topic: [u8; 32],
        _peers: Vec<PeerAddress>,
        handler: Arc<dyn sovra_core::group::GossipHandler>,
        spawn: Spawn,
    ) {
        self.net
            .gossip
            .lock()
            .expect("not poisoned")
            .insert(self.me, (topic, handler, spawn));
    }

    /// Delivers to every other switched-on computer on the topic, on its own task.
    async fn gossip_send(&self, topic: [u8; 32], message: Vec<u8>) {
        let off = self.net.off.lock().expect("not poisoned").clone();
        if off.contains(&self.me) {
            return;
        }
        let targets: Vec<_> = self
            .net
            .gossip
            .lock()
            .expect("not poisoned")
            .iter()
            .filter(|(device, (t, _, _))| {
                **device != self.me && *t == topic && !off.contains(device)
            })
            .map(|(device, (_, handler, spawn))| (*device, handler.clone(), spawn.clone()))
            .collect();
        for (device, handler, spawn) in targets {
            if self.net.deduplicate_gossip
                && !self
                    .net
                    .delivered_gossip
                    .lock()
                    .expect("not poisoned")
                    .insert((device, topic, Sha256::digest(&message).into()))
            {
                continue;
            }
            let message = message.clone();
            let net = self.net.clone();
            spawn(Box::pin(async move {
                handler.received(message.clone()).await;
                if let Some(sovra_core::swarm::audit::AuditGossip::Checkpoint(signed)) =
                    sovra_core::swarm::audit::AuditGossip::from_bytes(&message)
                {
                    net.completed_checkpoints
                        .lock()
                        .expect("not poisoned")
                        .insert((device, signed.checkpoint.size));
                }
            }));
        }
    }

    fn this_device(&self) -> DeviceId {
        self.me
    }

    fn sign(&self, message: &[u8]) -> Signature {
        fake_signature(&self.me, message)
    }

    fn verifier(&self) -> Arc<dyn SignatureVerifier + Send + Sync> {
        Arc::new(FakeVerifier)
    }

    fn cipher(&self) -> Arc<dyn sovra_core::group::GroupCipher> {
        self.cipher.clone()
    }

    fn supports_nearby_pairing(&self) -> bool {
        !self.net.no_discovery
    }

    fn set_pairing_open(&self, hint: Option<u8>) {
        let mut pairing = self.net.pairing.lock().expect("not poisoned");
        match hint {
            Some(hint) => {
                pairing.insert(self.me, hint);
            }
            None => {
                pairing.remove(&self.me);
            }
        }
    }

    async fn nearby_pairing(&self, hint: u8, _listen_ms: u64) -> Vec<PeerAddress> {
        let pairing = self.net.pairing.lock().expect("not poisoned").clone();
        pairing
            .into_iter()
            .filter(|(device, shown)| *device != self.me && *shown == hint)
            .map(|(device, _)| device)
            .map(|device| PeerAddress {
                device,
                relay: None,
                addrs: vec!["loopback".into()],
            })
            .collect()
    }

    fn address(&self) -> PeerAddress {
        PeerAddress {
            device: self.me,
            relay: None,
            addrs: vec!["loopback".into()],
        }
    }

    async fn serve(&self, handler: Arc<dyn PeerHandler>, _spawn: Spawn) {
        self.net
            .handlers
            .lock()
            .expect("not poisoned")
            .insert(self.me, handler);
        self.closed.notified().await;
    }

    async fn request(
        &self,
        to: &PeerAddress,
        request: PeerRequest,
    ) -> Result<PeerResponse, TransportError> {
        let off = self.net.off.lock().expect("not poisoned").clone();
        if off.contains(&self.me) || off.contains(&to.device) {
            return Err(TransportError::Unreachable("switched off".into()));
        }
        let handler = self
            .net
            .handlers
            .lock()
            .expect("not poisoned")
            .get(&to.device)
            .cloned()
            .ok_or_else(|| TransportError::Unreachable("not listening".into()))?;
        let slow = self.net.slow_pushes.lock().expect("not poisoned").clone();
        if let (Some(gate), PeerRequest::Push { knowledge, .. }) = (slow, &request)
            && !knowledge.is_empty()
        {
            let _through = gate.acquire().await.expect("the gate stays open");
        }
        match &request {
            PeerRequest::Ask { question, .. } => {
                let asked = (self.me, to.device, question.clone());
                self.net.asked.lock().expect("not poisoned").push(asked);
            }
            PeerRequest::SyncCheck { .. } => {
                let mut asked = self.net.catch_ups.lock().expect("not poisoned");
                asked.entry(to.device).or_default().0 += 1;
                drop(asked);
                if self
                    .net
                    .older
                    .lock()
                    .expect("not poisoned")
                    .contains(&to.device)
                {
                    // What the real wire answers when it cannot read a request.
                    return Ok(PeerResponse::Refused {
                        reason: sovra_core::group::Refusal::Malformed,
                    });
                }
            }
            PeerRequest::Sync { .. } => {
                let mut asked = self.net.catch_ups.lock().expect("not poisoned");
                asked.entry(to.device).or_default().1 += 1;
            }
            _ => {}
        }
        // Round-trip through JSON, as the real wire does, with its size cap.
        let encoded = serde_json::to_vec(&request).expect("encodes");
        assert!(
            encoded.len() <= sovra_core::group::MAX_PEER_MESSAGE_BYTES,
            "a request must fit one peer message"
        );
        let request: PeerRequest = serde_json::from_slice(&encoded).expect("decodes");
        let mut response = handler.handle(self.me, request).await;
        if matches!(response, PeerResponse::Joined { .. })
            && self
                .net
                .lose_next_joined
                .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(TransportError::Unreachable("the answer was lost".into()));
        }
        if let PeerResponse::AuditEntries { entries } = &mut response
            && let Some(prefix) = *self.net.audit_visible_prefix.lock().expect("not poisoned")
        {
            entries.retain(|entry| entry.body.seq <= prefix);
        }
        let encoded = serde_json::to_vec(&response).expect("encodes");
        assert!(
            encoded.len() <= sovra_core::group::MAX_PEER_MESSAGE_BYTES,
            "a reply must fit one peer message"
        );
        Ok(serde_json::from_slice(&encoded).expect("decodes"))
    }

    async fn close(&self) {
        self.closed.notify_waiters();
    }
}

#[derive(Default)]
struct MemoryStore(
    Mutex<GroupRecord>,
    std::sync::atomic::AtomicBool,
    StoreFaults,
);

/// Makes a test store's record unreadable, and counts what was done to it.
#[derive(Default)]
struct StoreFaults {
    unreadable: std::sync::atomic::AtomicBool,
    saves: std::sync::atomic::AtomicUsize,
    removes: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl GroupStore for MemoryStore {
    async fn load(&self) -> Result<GroupRecord, GroupStoreError> {
        if self.2.unreadable.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(GroupStoreError::Read("test file is damaged".into()));
        }
        Ok(self.0.lock().expect("not poisoned").clone())
    }

    async fn save(&self, record: &GroupRecord) -> Result<(), GroupStoreError> {
        if self.1.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(GroupStoreError::Write("test disk is full".into()));
        }
        self.2
            .saves
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        record.clone_into(&mut self.0.lock().expect("not poisoned"));
        Ok(())
    }

    async fn remove(&self) -> Result<(), GroupStoreError> {
        self.2
            .removes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *self.0.lock().expect("not poisoned") = GroupRecord::default();
        Ok(())
    }
}

/// Where a test computer keeps the records of its further groups.
#[derive(Default)]
struct MemoryStores(Mutex<Vec<Arc<MemoryStore>>>);

#[async_trait::async_trait]
impl sovra_core::group::GroupStores for MemoryStores {
    async fn existing(&self) -> Vec<Arc<dyn GroupStore>> {
        self.0
            .lock()
            .expect("not poisoned")
            .iter()
            .filter(|store| store.0.lock().expect("not poisoned").group.is_some())
            .map(|store| store.clone() as Arc<dyn GroupStore>)
            .collect()
    }

    fn fresh(&self) -> Option<Arc<dyn GroupStore>> {
        let store = Arc::new(MemoryStore::default());
        self.0.lock().expect("not poisoned").push(store.clone());
        Some(store)
    }
}

/// One computer: a full runtime with its events.
struct Computer {
    device: DeviceId,
    client: Client,
    events: async_channel::Receiver<Event>,
    store: Arc<MemoryStore>,
    /// The records of its further groups.
    more: Arc<MemoryStores>,
    /// The roster and group list arrive from separate tasks. Awaiting a roster
    /// must not discard a list that the screen would already have remembered.
    memberships: Mutex<Option<Vec<sovra_core::group::GroupSummary>>>,
    /// Its Downloads folder.
    downloads: tempfile::TempDir,
}

impl Computer {
    fn start(net: &Arc<Network>, n: u8) -> Self {
        Self::start_with(net, n, None)
    }

    /// A computer whose AI (for helping the group) is `helper`.
    fn start_with(
        net: &Arc<Network>,
        n: u8,
        helper: Option<Arc<dyn sovra_core::group::WorkModel>>,
    ) -> Self {
        Self::start_full(net, n, helper, Arc::new(MemoryStore::default()))
    }

    /// Switches the computer off, and waits until it is. Before that it may still save,
    /// over what a test writes into its record or what it saves when switched on again.
    async fn switch_off(self) {
        self.stop().await;
    }

    async fn stop(&self) {
        let stopped = self.client.stopped();
        self.client
            .send(Command::Shutdown)
            .expect("runtime accepts commands");
        tokio::time::timeout(WAIT, stopped)
            .await
            .expect("it stops in time");
    }

    /// The same computer switched on again with what it saved.
    fn restart(net: &Arc<Network>, n: u8, store: Arc<MemoryStore>) -> Self {
        Self::start_full(net, n, None, store)
    }

    fn start_full(
        net: &Arc<Network>,
        n: u8,
        helper: Option<Arc<dyn sovra_core::group::WorkModel>>,
        store: Arc<MemoryStore>,
    ) -> Self {
        Self::open(net, n, helper, store, None)
    }

    fn open(
        net: &Arc<Network>,
        n: u8,
        helper: Option<Arc<dyn sovra_core::group::WorkModel>>,
        store: Arc<MemoryStore>,
        training: Option<TrainingConfig>,
    ) -> Self {
        Self::open_with(net, n, helper, store, training, Arc::default())
    }

    /// The same computer switched on again with every group it saved.
    fn restart_all(
        net: &Arc<Network>,
        n: u8,
        store: Arc<MemoryStore>,
        more: Arc<MemoryStores>,
    ) -> Self {
        Self::open_with(net, n, None, store, None, more)
    }

    fn open_with(
        net: &Arc<Network>,
        n: u8,
        helper: Option<Arc<dyn sovra_core::group::WorkModel>>,
        store: Arc<MemoryStore>,
        training: Option<TrainingConfig>,
        more: Arc<MemoryStores>,
    ) -> Self {
        Self::open_remembering(net, n, helper, store, training, more, None)
    }

    /// As `open_with`, for a computer that also has saved details of its own.
    fn open_remembering(
        net: &Arc<Network>,
        n: u8,
        helper: Option<Arc<dyn sovra_core::group::WorkModel>>,
        store: Arc<MemoryStore>,
        training: Option<TrainingConfig>,
        more: Arc<MemoryStores>,
        memory: Option<sovra_runtime::MemoryFactory>,
    ) -> Self {
        let services = RuntimeServices {
            training,
            memory,
            ..RuntimeServices::default()
        };
        Self::open_serving(net, n, helper, store, more, services)
    }

    /// A computer that has more than groups, such as an AI or a memory.
    fn open_serving(
        net: &Arc<Network>,
        n: u8,
        helper: Option<Arc<dyn sovra_core::group::WorkModel>>,
        store: Arc<MemoryStore>,
        more: Arc<MemoryStores>,
        services: RuntimeServices,
    ) -> Self {
        let device = DeviceId([n; 32]);
        let downloads = tempfile::tempdir().expect("temporary Downloads");
        let transport: Arc<dyn GroupTransport> = Arc::new(LoopTransport {
            me: device,
            net: net.clone(),
            closed: tokio::sync::Notify::new(),
            cipher: Arc::new(FakeCipher {
                me: device,
                next: std::sync::atomic::AtomicU64::new(0),
            }),
        });
        let client = sovra_runtime::start_with_services(
            "group-test",
            AgentConfig::default(),
            RuntimeServices {
                groups: Some(GroupServices {
                    transport: Box::new(move |_relay| {
                        let transport = transport.clone();
                        Box::pin(async move { Ok(transport) })
                    }),
                    store: store.clone(),
                    qr: None,
                    helper_model: helper,
                    more: Some(more.clone()),
                    network: None,
                    blobs_dir: None,
                    downloads: Some(downloads.path().to_path_buf()),
                }),
                ..services
            },
        )
        .expect("runtime starts");
        let events = client.events();
        Self {
            device,
            client,
            events,
            store,
            more,
            memberships: Mutex::default(),
            downloads,
        }
    }

    fn send(&self, command: GroupCommand) {
        *self.memberships.lock().expect("not poisoned") = None;
        self.client
            .send(Command::Group(command))
            .expect("runtime accepts commands");
    }

    /// Forgets every event already waiting, so the next wait only sees what
    /// happens from now on.
    fn forget_events_so_far(&self) {
        *self.memberships.lock().expect("not poisoned") = None;
        while self.events.try_recv().is_ok() {}
    }

    /// Waits for a group event matching `pred` and returns what it extracted.
    async fn wait<T>(&self, pred: impl FnMut(GroupEvent) -> Option<T>) -> T {
        self.wait_within(WAIT, pred).await
    }

    /// As `wait`, with the time allowed chosen by the caller.
    async fn wait_within<T>(
        &self,
        limit: Duration,
        mut pred: impl FnMut(GroupEvent) -> Option<T>,
    ) -> T {
        tokio::time::timeout(limit, async {
            loop {
                if let Event::Group(event) = self.events.recv().await.expect("runtime running") {
                    let event = *event;
                    let memberships = if let GroupEvent::Memberships(groups) = &event {
                        Some(groups.clone())
                    } else {
                        None
                    };
                    if let Some(found) = pred(event) {
                        return found;
                    }
                    if let Some(groups) = memberships {
                        *self.memberships.lock().expect("not poisoned") = Some(groups);
                    }
                }
            }
        })
        .await
        .expect("expected group event in time")
    }

    async fn roster(&self, pred: impl Fn(&GroupState) -> bool) -> GroupState {
        self.wait(|event| match event {
            GroupEvent::Loaded {
                group: Some(state), ..
            }
            | GroupEvent::Changed(state)
                if pred(&state) =>
            {
                Some(state)
            }
            _ => None,
        })
        .await
    }

    async fn knowledge(&self, pred: impl Fn(&[SharedDetail]) -> bool) -> Vec<SharedDetail> {
        self.wait(|event| match event {
            GroupEvent::Knowledge(details) if pred(&details) => Some(details),
            _ => None,
        })
        .await
    }

    async fn artifacts(&self, pred: impl Fn(&[SharedArtifact]) -> bool) -> Vec<SharedArtifact> {
        self.wait(|event| match event {
            GroupEvent::Artifacts(artifacts) if pred(&artifacts) => Some(artifacts),
            _ => None,
        })
        .await
    }

    async fn link(&self) -> String {
        self.wait(|event| match event {
            GroupEvent::InviteReady { link, .. } => Some(link),
            _ => None,
        })
        .await
    }
}

impl Computer {
    async fn audit(
        &self,
        pred: impl Fn(&sovra_core::swarm::audit::AuditSummary) -> bool,
    ) -> sovra_core::swarm::audit::AuditSummary {
        self.wait(|event| match event {
            GroupEvent::Audit(summary) if pred(&summary) => Some(summary),
            _ => None,
        })
        .await
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_share_is_signed_into_an_audit_history_that_is_rechecked_on_start() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 41);
    mum.send(GroupCommand::Create {
        name: "Smith Plumbing".into(),
        your_name: "Mum".into(),
        computer_name: "Office".into(),
    });
    mum.roster(|state| state.name == "Smith Plumbing").await;
    mum.send(GroupCommand::Share {
        text: "The van's MOT is due in May".into(),
        about: Vec::new(),
        with: None,
    });
    let summary = mum.audit(|s| s.shared == 1).await;
    assert!(summary.checked);
    assert_eq!(summary.records, 1);
    assert_eq!(summary.recent[0].words, "Shared a detail with the group");
    let saved = mum.store.0.lock().expect("not poisoned").clone();
    assert_eq!(saved.audit.len(), 1);
    // Only the hash is kept, never the words.
    let json = serde_json::to_string(&saved.audit).expect("encodes");
    assert!(!json.contains("MOT"));
    let fingerprint = summary.fingerprint.clone();
    let store = mum.store.clone();
    mum.switch_off().await;

    // Switched on again: the history re-verifies and keeps growing.
    let again = Computer::restart(&net, 41, store.clone());
    again.send(GroupCommand::Load);
    let reloaded = again.audit(|s| s.records == 1).await;
    assert!(reloaded.checked);
    assert_eq!(reloaded.fingerprint, fingerprint);
    again.switch_off().await;

    // Someone edits the saved history: it no longer verifies and is not extended.
    {
        let mut record = store.0.lock().expect("not poisoned");
        record.audit[0].body.at = sovra_core::Timestamp(0);
    }
    let tampered = Computer::restart(&net, 41, store.clone());
    tampered.send(GroupCommand::Load);
    let refused = tampered.audit(|s| !s.checked).await;
    assert_eq!(refused.records, 0);
    tampered.send(GroupCommand::Share {
        text: "Another detail".into(),
        about: Vec::new(),
        with: None,
    });
    tampered
        .knowledge(|details| has(details, "Another detail"))
        .await;
    assert_eq!(store.0.lock().expect("not poisoned").audit.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_group_shares_one_checked_audit_history_across_computers() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 51);
    let dad = Computer::start(&net, 52);
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Mum's laptop".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Dad's desktop".into(),
    });
    dad.roster(|state| state.people.len() == 2).await;
    mum.send(GroupCommand::Share {
        text: "The van's MOT is due in May".into(),
        about: Vec::new(),
        with: None,
    });
    mum.audit(|s| s.records == 1).await;

    // Dad's next sync brings a checked copy of Mum's history.
    dad.send(GroupCommand::Load);
    let dads = dad.audit(|s| s.other_records >= 1).await;
    assert_eq!(dads.other_computers, 1);
    assert_eq!(dads.forked, Vec::<String>::new());
    let saved = dad.store.0.lock().expect("not poisoned").clone();
    assert_eq!(saved.peer_audit.len(), 1);
    assert_eq!(saved.peer_audit[0].body.author, mum.device);
    assert!(saved.audit.is_empty(), "Dad's own history is his alone");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn computers_witness_each_others_history_over_the_broadcast_topic() {
    let net = Arc::new(Network {
        deduplicate_gossip: true,
        audit_visible_prefix: Mutex::new(Some(0)),
        ..Network::default()
    });
    let mum = Computer::start(&net, 71);
    let dad = Computer::start(&net, 72);
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Mum's laptop".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Dad's desktop".into(),
    });
    dad.roster(|state| state.people.len() == 2).await;
    mum.roster(|state| state.admits(&dad.device)).await;
    for text in ["The van's MOT is due in May", "Water the garden on Sunday"] {
        mum.send(GroupCommand::Share {
            text: text.into(),
            about: Vec::new(),
            with: None,
        });
    }
    mum.audit(|s| s.records == 2).await;
    // A checkpoint must be enough even when its receiver has no history yet.
    // Real gossip suppresses a repeated payload, so another Load cannot repair it.
    assert_eq!(
        dad.store.0.lock().expect("not poisoned").peer_audit,
        Vec::new()
    );
    tokio::time::timeout(WAIT, async {
        while !net
            .gossip
            .lock()
            .expect("not poisoned")
            .contains_key(&dad.device)
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("Dad joined the broadcast topic");
    mum.send(GroupCommand::Load);
    tokio::time::timeout(WAIT, async {
        while !net
            .completed_checkpoints
            .lock()
            .expect("not poisoned")
            .contains(&(dad.device, 2))
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the checkpoint arrived before its history");
    *net.audit_visible_prefix.lock().expect("not poisoned") = Some(1);
    dad.send(GroupCommand::Load);
    dad.audit(|s| s.other_records == 1).await;
    assert!(
        mum.store
            .0
            .lock()
            .expect("not poisoned")
            .audit_witnesses
            .is_empty(),
        "a partial history is not enough to sign"
    );
    // A later bounded sync completes the history without another checkpoint.
    *net.audit_visible_prefix.lock().expect("not poisoned") = Some(2);
    dad.send(GroupCommand::Load);
    let vouched = mum.audit(|s| s.witnesses >= 1).await;
    assert_eq!(vouched.witnessed_records, 2);
    let saved = mum.store.0.lock().expect("not poisoned").clone();
    assert_eq!(saved.audit_witnesses.len(), 1);
    assert_eq!(saved.audit_witnesses[0].witness, dad.device);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_department_share_reaches_only_its_members() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 61);
    let dad = Computer::start(&net, 62);
    let gran = Computer::start(&net, 63);
    mum.send(GroupCommand::Create {
        name: "Smith Plumbing".into(),
        your_name: "Mum".into(),
        computer_name: "Office".into(),
    });
    mum.roster(|state| state.name == "Smith Plumbing").await;
    for (who, name) in [(&dad, "Dad"), (&gran, "Gran")] {
        mum.send(GroupCommand::InvitePerson {
            name: name.into(),
            role: Role::Member,
        });
        let link = mum.link().await;
        who.send(GroupCommand::Join {
            link,
            computer_name: format!("{name}'s laptop"),
        });
        who.roster(|state| state.admits(&who.device)).await;
    }
    let roster = mum.roster(|state| state.people.len() == 3).await;
    let person_of = |device: &DeviceId| roster.owner_of(device).expect("member").person;
    let legal = sovra_core::swarm::department::DepartmentId::new("legal").expect("valid");
    mum.send(GroupCommand::SetDepartment {
        slug: legal.clone(),
        name: "Legal".into(),
        members: BTreeSet::from([person_of(&mum.device), person_of(&gran.device)]),
    });
    let roster = mum.roster(|state| !state.departments.is_empty()).await;
    let id = sovra_core::group::department_ref(&roster.group, &legal);
    // Dad isn't in Legal: he is told so and nothing is shared.
    dad.roster(|state| !state.departments.is_empty()).await;
    dad.send(GroupCommand::ShareInDepartment {
        department: id,
        text: "Dad tries Legal".into(),
        about: Vec::new(),
    });
    dad.wait(|event| match event {
        GroupEvent::Problem(_) => Some(()),
        _ => None,
    })
    .await;
    gran.roster(|state| !state.departments.is_empty()).await;
    mum.send(GroupCommand::ShareInDepartment {
        department: id,
        text: "The Jones contract renews in June".into(),
        about: Vec::new(),
    });
    mum.knowledge(|details| has(details, "Jones contract"))
        .await;
    gran.send(GroupCommand::Load);
    let seen = gran
        .knowledge(|details| has(details, "Jones contract"))
        .await;
    let detail = seen
        .iter()
        .find(|d| d.text.contains("Jones"))
        .expect("shared");
    assert_eq!(detail.space, sovra_core::group::Space::Department { id });
    // Dad syncs too, and gets the whole group's details but never Legal's.
    mum.send(GroupCommand::Share {
        text: "The van is booked for Friday".into(),
        about: Vec::new(),
        with: None,
    });
    dad.send(GroupCommand::Load);
    let dads = dad.knowledge(|details| has(details, "van is booked")).await;
    assert!(!dads.iter().any(|d| d.text.contains("Jones")));
    assert!(!dads.iter().any(|d| d.text.contains("Dad tries")));
}

fn has(details: &[SharedDetail], text: &str) -> bool {
    details
        .iter()
        .any(|detail| detail.text.contains(text) && detail.usable())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_family_forms_a_group_and_shares_knowledge_across_computers() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 1);
    let dad = Computer::start(&net, 2);
    let mum_imac = Computer::start(&net, 3);

    // Mum founds the group.
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Mum's laptop".into(),
    });
    let founded = mum.roster(|state| state.name == "Family").await;
    assert_eq!(founded.role_of(&mum.device), Some(Role::Admin));

    // Dad joins with a person invite.
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Dad's desktop".into(),
    });
    let joined = dad.roster(|state| state.people.len() == 2).await;
    assert_eq!(joined.role_of(&dad.device), Some(Role::Member));
    mum.roster(|state| state.admits(&dad.device)).await;

    // Mum adds her own second computer; it joins as Mum, not as a new person.
    mum.send(GroupCommand::InviteComputer);
    let link = mum.link().await;
    mum_imac.send(GroupCommand::Join {
        link,
        computer_name: "Mum's iMac".into(),
    });
    let roster = mum_imac
        .roster(|state| state.admits(&mum_imac.device))
        .await;
    assert_eq!(roster.people.len(), 2);
    assert_eq!(
        roster.owner_of(&mum_imac.device).map(|m| m.name.clone()),
        Some("Mum".into())
    );
    dad.roster(|state| state.admits(&mum_imac.device)).await;

    // Dad shares a detail; both of Mum's computers receive it, attributed to Dad.
    dad.send(GroupCommand::Share {
        text: "The boiler service is booked for 12 March".into(),
        about: vec!["boiler".into()],
        with: None,
    });
    let mut boiler = None;
    for computer in [&mum, &mum_imac] {
        let details = computer.knowledge(|details| has(details, "12 March")).await;
        let detail = details
            .iter()
            .find(|detail| detail.text.contains("12 March"))
            .expect("shared");
        assert_eq!(detail.shared_by, "Dad");
        assert_eq!(detail.computer, "Dad's desktop");
        boiler = Some(detail.id);
    }
    let boiler = boiler.expect("seen on Mum's computers");

    // Mum's iMac is switched off; Dad shares again; it catches up when opened.
    net.off
        .lock()
        .expect("not poisoned")
        .insert(mum_imac.device);
    dad.send(GroupCommand::Share {
        text: "Gran arrives on Friday by train".into(),
        about: Vec::new(),
        with: None,
    });
    mum.knowledge(|details| has(details, "Gran arrives")).await;
    net.off
        .lock()
        .expect("not poisoned")
        .remove(&mum_imac.device);
    mum_imac.send(GroupCommand::Load);
    mum_imac
        .knowledge(|details| has(details, "Gran arrives"))
        .await;

    // Mum corrects Dad's detail; everyone sees the correction replace it.
    mum.send(GroupCommand::Correct {
        details: vec![boiler],
        text: "The boiler service moved to 19 March".into(),
    });
    let details = dad.knowledge(|details| has(details, "19 March")).await;
    let old = details
        .iter()
        .find(|detail| detail.id == boiler)
        .expect("kept in history");
    assert!(matches!(old.status, DetailStatus::Replaced { .. }));
    assert!(!old.usable());

    // Mum removes Dad: his computer leaves the group and can no longer share.
    let dad_person = joined.owner_of(&dad.device).expect("member").person;
    mum.send(GroupCommand::RemovePerson { person: dad_person });
    dad.wait(|event| matches!(event, GroupEvent::LeftGroup).then_some(()))
        .await;
    let after = mum.roster(|state| !state.admits(&dad.device)).await;
    assert_eq!(after.people.len(), 1);
    // His earlier details are kept but no longer used.
    let details = mum
        .knowledge(|details| details.iter().any(|d| d.from_former_member))
        .await;
    assert!(!has(&details, "Gran arrives"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_used_or_foreign_invite_is_refused_and_members_cannot_invite_people() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 11);
    let dad = Computer::start(&net, 12);
    let stranger = Computer::start(&net, 13);

    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    let family = mum.roster(|state| state.name == "Family").await;
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link: link.clone(),
        computer_name: "Desktop".into(),
    });
    dad.roster(|state| state.people.len() == 2).await;

    // The same link a second time: refused.
    stranger.send(GroupCommand::Join {
        link,
        computer_name: "Unknown".into(),
    });
    stranger
        .wait(|event| {
            matches!(
                event,
                GroupEvent::Problem(
                    sovra_core::group::GroupProblem::BadInvite
                        | sovra_core::group::GroupProblem::InviteUsed
                )
            )
            .then_some(())
        })
        .await;

    // A member asking to invite a person is told only admins can.
    dad.send(GroupCommand::InvitePerson {
        name: "Friend".into(),
        role: Role::Member,
    });
    dad.wait(|event| {
        matches!(
            event,
            GroupEvent::Problem(sovra_core::group::GroupProblem::NotAllowed)
        )
        .then_some(())
    })
    .await;

    // A stranger pushing knowledge is refused at the door.
    let handler = net
        .handlers
        .lock()
        .expect("not poisoned")
        .get(&mum.device)
        .cloned()
        .expect("mum listening");
    let response = handler
        .handle(
            stranger.device,
            PeerRequest::Push {
                group: family.group,
                membership: Vec::new(),
                knowledge: Vec::new(),
            },
        )
        .await;
    assert_eq!(
        response,
        PeerResponse::Refused {
            reason: sovra_core::group::Refusal::NotAMember
        }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shared_artifacts_reach_a_new_member_in_rounds_and_edits_become_new_versions() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 21);
    let dad = Computer::start(&net, 22);

    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Family").await;

    // More than one message can carry: 20 artifacts of 400 KB each.
    let big = "x".repeat(400 * 1024);
    for n in 0..20 {
        mum.send(GroupCommand::ShareArtifact {
            title: format!("Recipe {n}"),
            kind: sovra_core::artifacts::ArtifactKind::Document,
            language: String::new(),
            content: format!("{n}{big}"),
            new_version_of: None,
            local_id: String::new(),
            with: None,
            space: None,
            request_id: None,
        });
        mum.artifacts(|artifacts| artifacts.len() == n + 1).await;
    }
    mum.send(GroupCommand::ShareArtifact {
        title: "Shopping list".into(),
        kind: sovra_core::artifacts::ArtifactKind::Checklist,
        language: String::new(),
        content: "- milk".into(),
        new_version_of: None,
        local_id: String::new(),
        with: None,
        space: None,
        request_id: None,
    });
    let list = mum
        .artifacts(|artifacts| artifacts.len() == 21)
        .await
        .into_iter()
        .find(|artifact| artifact.title == "Shopping list")
        .expect("shared");
    assert_eq!(list.shared_by, "Mum");

    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Desktop".into(),
    });
    // Joining and then carrying 8 MB across several rounds is this file's largest
    // single step, so it gets the longer limit.
    let received = dad
        .wait_within(BULK_WAIT, |event| match event {
            GroupEvent::Artifacts(artifacts) if artifacts.len() == 21 => Some(artifacts),
            _ => None,
        })
        .await;
    assert!(received.iter().all(SharedArtifact::is_latest));

    // Dad edits his copy of the list and shares it back as its newest version.
    dad.send(GroupCommand::ShareArtifact {
        title: "Shopping list".into(),
        kind: sovra_core::artifacts::ArtifactKind::Checklist,
        language: String::new(),
        content: "- milk\n- bread".into(),
        new_version_of: Some(list.id),
        local_id: String::new(),
        with: None,
        space: None,
        request_id: None,
    });
    let seen = mum
        .artifacts(|artifacts| artifacts.iter().any(|a| a.content.contains("bread")))
        .await;
    let newest = seen
        .iter()
        .find(|a| a.content.contains("bread"))
        .expect("new version");
    assert_eq!(newest.shared_by, "Dad");
    assert_eq!(newest.replaces, vec![list.id]);
    let old = seen.iter().find(|a| a.id == list.id).expect("kept");
    assert!(matches!(old.status, DetailStatus::Replaced { .. }));

    // Too big to share: refused before anything is signed.
    mum.send(GroupCommand::ShareArtifact {
        title: "Huge".into(),
        kind: sovra_core::artifacts::ArtifactKind::Data,
        language: String::new(),
        content: "x".repeat(sovra_core::group::MAX_SHARED_ARTIFACT_BYTES + 1),
        new_version_of: None,
        local_id: String::new(),
        with: None,
        space: None,
        request_id: None,
    });
    mum.wait(|event| matches!(event, GroupEvent::Problem(_)).then_some(()))
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shared_content_is_sealed_on_disk_and_removing_someone_rotates_the_key() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 31);
    let dad = Computer::start(&net, 32);
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Desktop".into(),
    });
    let joined = dad.roster(|state| state.people.len() == 2).await;

    mum.send(GroupCommand::Share {
        text: "The spare key is under the blue pot".into(),
        about: Vec::new(),
        with: None,
    });
    dad.knowledge(|details| has(details, "blue pot")).await;
    for computer in [&mum, &dad] {
        let saved = serde_json::to_string(&*computer.store.0.lock().expect("not poisoned"))
            .expect("encodes");
        assert!(!saved.contains("blue pot"), "only sealed words are saved");
        assert!(saved.contains("key_grant") && saved.contains("sealed"));
    }
    let keys_before = lane_keys(&mum.store);
    assert_eq!(keys_before.len(), 1);
    assert_eq!(keys_before[0].1, BTreeSet::from([mum.device, dad.device]));

    let dad_person = joined.owner_of(&dad.device).expect("member").person;
    mum.send(GroupCommand::RemovePerson { person: dad_person });
    mum.roster(|state| !state.admits(&dad.device)).await;
    mum.send(GroupCommand::Share {
        text: "New wifi password is on the fridge".into(),
        about: Vec::new(),
        with: None,
    });
    mum.knowledge(|details| has(details, "fridge")).await;
    let keys_after = lane_keys(&mum.store);
    assert_eq!(keys_after.len(), 2, "a fresh key after the removal");
    let fresh = keys_after
        .iter()
        .find(|(id, _)| *id != keys_before[0].0)
        .expect("new key");
    assert_eq!(
        fresh.1,
        BTreeSet::from([mum.device]),
        "Dad never gets the new key"
    );
}

/// Two people who may both add can hand out the same key id with different
/// contents, and seal things with each. A computer given both copies reads
/// everything sealed under that id, and stops writing with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_id_handed_out_twice_with_different_keys_hides_nothing() {
    use sovra_core::group::{
        Bytes, GroupCipher as _, KnowledgeBody, UnsignedKnowledge, sealed_aad,
    };

    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 61);
    let dad = Computer::start(&net, 62);
    let sam = Computer::start(&net, 63);
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    for (computer, name) in [(&dad, "Dad"), (&sam, "Sam")] {
        mum.send(GroupCommand::InvitePerson {
            name: name.into(),
            role: Role::Member,
        });
        let link = mum.link().await;
        computer.send(GroupCommand::Join {
            link,
            computer_name: format!("{name}'s computer"),
        });
        computer
            .roster(|state| state.admits(&computer.device))
            .await;
    }
    dad.roster(|state| state.people.len() == 3).await;
    mum.send(GroupCommand::Share {
        text: "The spare key is under the blue pot".into(),
        about: Vec::new(),
        with: None,
    });
    dad.knowledge(|details| has(details, "blue pot")).await;
    let store = dad.store.clone();
    let dad_device = dad.device;
    dad.switch_off().await;

    // Sam's computer signs a second grant of Mum's key id, written as if it had
    // never seen hers and dated before it, carrying a different key for Dad, and
    // seals a note of its own with that key.
    {
        let mut record = store.0.lock().expect("not poisoned");
        let (group, lane, key) = record
            .knowledge
            .iter()
            .find_map(|op| match &op.unsigned().body {
                KnowledgeBody::KeyGrant { key, .. } => {
                    Some((op.unsigned().group, op.unsigned().lane, *key))
                }
                _ => None,
            })
            .expect("Mum's grant");
        let cipher = FakeCipher {
            me: sam.device,
            next: std::sync::atomic::AtomicU64::new(0),
        };
        let other = [7u8; 32];
        let sign = |unsigned: UnsignedKnowledge| {
            let signature = fake_signature(&sam.device, &unsigned.signing_bytes());
            unsigned.sign(signature)
        };
        let grant = sign(UnsignedKnowledge {
            group,
            lane,
            author: sam.device,
            seq: 1,
            prev: None,
            deps: Vec::new(),
            at: sovra_core::Timestamp(0),
            membership_heads: Vec::new(),
            payload_hash: None,
            body: KnowledgeBody::KeyGrant {
                key,
                grants: vec![(
                    dad_device,
                    Bytes::from(cipher.seal_for(&dad_device, &other).expect("seals")),
                )],
            },
        });
        let note = serde_json::to_vec(&KnowledgeBody::Share {
            text: "The shed code is 4812".into(),
            about: Vec::new(),
            valid_at: None,
            replaces: Vec::new(),
        })
        .expect("encodes");
        let aad = sealed_aad(&group, &lane, &key, &sam.device);
        let sealed = sign(UnsignedKnowledge {
            group,
            lane,
            author: sam.device,
            seq: 2,
            prev: Some(grant.hash()),
            deps: Vec::new(),
            at: sovra_core::Timestamp(1),
            membership_heads: Vec::new(),
            payload_hash: None,
            body: KnowledgeBody::Sealed {
                key,
                ciphertext: Bytes::from(cipher.encrypt(&other, &aad, &note).expect("encrypts")),
            },
        });
        record.knowledge.push(grant);
        record.knowledge.push(sealed);
        // As on a computer that learns all of this in one go.
        record.lane_keys.clear();
    }
    net.off.lock().expect("not poisoned").insert(mum.device);
    net.off.lock().expect("not poisoned").insert(sam.device);

    let dad = Computer::restart(&net, 62, store);
    dad.send(GroupCommand::Load);
    let seen = dad
        .knowledge(|details| has(details, "blue pot") && has(details, "shed code"))
        .await;
    assert_eq!(
        seen.len(),
        2,
        "both notes sealed under the one key id are read"
    );

    // The doubtful key is not written with again: Dad's next note gets a fresh one.
    let keys_before = lane_keys(&dad.store).len();
    dad.send(GroupCommand::Share {
        text: "Bins go out on Tuesday".into(),
        about: Vec::new(),
        with: None,
    });
    dad.knowledge(|details| has(details, "Bins go out")).await;
    assert_eq!(lane_keys(&dad.store).len(), keys_before + 1);
}

impl Computer {
    /// Presses "Check now" and waits until that catch-up has finished.
    async fn caught_up(&self) {
        self.forget_events_so_far();
        self.send(GroupCommand::CheckNow);
        let mut started = false;
        self.wait(|event| match event {
            GroupEvent::Network(network) if network.checking => {
                started = true;
                None
            }
            GroupEvent::Network(network) if started && network.checked_at.is_some() => Some(()),
            _ => None,
        })
        .await;
    }
}

/// How many (short questions, full lists) `device` has been sent.
fn catch_ups(net: &Network, device: &DeviceId) -> (usize, usize) {
    net.catch_ups
        .lock()
        .expect("not poisoned")
        .get(device)
        .copied()
        .unwrap_or_default()
}

/// A group at rest catches up by comparing a few bytes: neither computer lists
/// every operation it holds. When something is missing the full exchange runs
/// as it always did.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_at_rest_catches_up_without_listing_everything_it_holds() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 71);
    let dad = Computer::start(&net, 72);
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Desktop".into(),
    });
    dad.roster(|state| state.people.len() == 2).await;
    mum.roster(|state| state.admits(&dad.device)).await;
    mum.send(GroupCommand::Share {
        text: "The spare key is under the blue pot".into(),
        about: Vec::new(),
        with: None,
    });
    dad.knowledge(|details| has(details, "blue pot")).await;
    // Let whatever the join and the share started settle.
    dad.caught_up().await;
    mum.caught_up().await;
    dad.caught_up().await;

    let before = catch_ups(&net, &mum.device);
    for _ in 0..3 {
        dad.caught_up().await;
    }
    let after = catch_ups(&net, &mum.device);
    assert!(
        after.0 >= before.0 + 3,
        "asked in a few bytes: {before:?} {after:?}"
    );
    assert_eq!(after.1, before.1, "and never sent the full list");

    // Mum shares while Dad cannot be reached.
    net.off.lock().expect("not poisoned").insert(dad.device);
    mum.send(GroupCommand::Share {
        text: "Bins go out on Tuesday".into(),
        about: Vec::new(),
        with: None,
    });
    mum.knowledge(|details| has(details, "Bins go out")).await;
    net.off.lock().expect("not poisoned").remove(&dad.device);
    // The short question notices the difference and the note still arrives.
    dad.send(GroupCommand::CheckNow);
    dad.knowledge(|details| has(details, "Bins go out")).await;
}

/// A computer on a Sovra from before the short question still syncs both ways:
/// it is asked once, cannot read it, and gets the full list from then on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_on_an_older_sovra_still_catches_up_both_ways() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 74);
    let dad = Computer::start(&net, 75);
    // Mum's computer has not been updated.
    net.older.lock().expect("not poisoned").insert(mum.device);
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Desktop".into(),
    });
    dad.roster(|state| state.people.len() == 2).await;
    mum.roster(|state| state.admits(&dad.device)).await;

    // Each shares while the other is out of reach, so only a catch-up can
    // carry it across.
    net.off.lock().expect("not poisoned").insert(dad.device);
    mum.send(GroupCommand::Share {
        text: "The spare key is under the blue pot".into(),
        about: Vec::new(),
        with: None,
    });
    mum.knowledge(|details| has(details, "blue pot")).await;
    dad.send(GroupCommand::Share {
        text: "The boiler service is booked".into(),
        about: Vec::new(),
        with: None,
    });
    dad.knowledge(|details| has(details, "boiler")).await;
    net.off.lock().expect("not poisoned").remove(&dad.device);

    dad.send(GroupCommand::CheckNow);
    dad.knowledge(|details| has(details, "blue pot")).await;
    mum.knowledge(|details| has(details, "boiler")).await;
    dad.caught_up().await;
    dad.caught_up().await;
    let (short, full) = catch_ups(&net, &mum.device);
    assert_eq!(short, 1, "asked the short question once, then not again");
    assert!(full >= 3, "and sent the full list each time: {full}");
}

/// A rewrite of another computer's history caught from a checkpoint leaves no
/// entry behind as proof: the saved list of such computers brings the warning
/// back after a restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_warning_about_a_rewritten_history_is_still_there_after_a_restart() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 77);
    let dad = Computer::start(&net, 78);
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Desktop".into(),
    });
    dad.roster(|state| state.people.len() == 2).await;
    let store = dad.store.clone();
    dad.switch_off().await;
    // What `keep_fork_warning` saves when a checkpoint shows a rewrite.
    store
        .0
        .lock()
        .expect("not poisoned")
        .audit_forked
        .insert(mum.device);
    let dad = Computer::restart(&net, 78, store);
    dad.send(GroupCommand::Load);
    let summary = dad.audit(|summary| !summary.forked.is_empty()).await;
    assert_eq!(summary.forked, vec![mum.device.fingerprint()]);
}

/// Each lane key in a saved record and the computers it was granted to.
fn lane_keys(store: &MemoryStore) -> Vec<(String, BTreeSet<DeviceId>)> {
    let saved = serde_json::to_value(&*store.0.lock().expect("not poisoned")).expect("encodes");
    let mut keys: BTreeMap<String, BTreeSet<DeviceId>> = BTreeMap::new();
    for op in saved["knowledge"].as_array().expect("ops") {
        let body = &op["body"];
        if body["op"] == "key_grant" {
            let entry = keys.entry(body["key"].to_string()).or_default();
            for grant in body["grants"].as_array().expect("grants") {
                entry.insert(serde_json::from_value(grant[0].clone()).expect("device"));
            }
        }
    }
    keys.into_iter().collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn something_shared_with_just_one_person_never_reaches_anyone_else() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 41);
    let dad = Computer::start(&net, 42);
    let sam = Computer::start(&net, 43);
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    for (computer, name) in [(&dad, "Dad"), (&sam, "Sam")] {
        mum.send(GroupCommand::InvitePerson {
            name: name.into(),
            role: Role::Member,
        });
        let link = mum.link().await;
        computer.send(GroupCommand::Join {
            link,
            computer_name: format!("{name}'s computer"),
        });
        computer
            .roster(|state| state.admits(&computer.device))
            .await;
    }
    let roster = mum.roster(|state| state.people.len() == 3).await;
    let dad_person = roster.owner_of(&dad.device).expect("Dad").person;

    mum.send(GroupCommand::Share {
        text: "Sam's surprise party is on Friday".into(),
        about: Vec::new(),
        with: Some(dad_person),
    });
    let details = dad
        .knowledge(|details| has(details, "surprise party"))
        .await;
    let party = details
        .iter()
        .find(|detail| detail.text.contains("surprise party"))
        .expect("shared with Dad");
    assert!(matches!(party.space, sovra_core::group::Space::Pair { .. }));

    // A group-wide share after it, so Sam certainly syncs past the private one.
    mum.send(GroupCommand::Share {
        text: "Bins go out on Tuesday".into(),
        about: Vec::new(),
        with: None,
    });
    sam.knowledge(|details| has(details, "Bins go out")).await;
    sam.send(GroupCommand::Load);
    let seen = sam.knowledge(|details| has(details, "Bins go out")).await;
    assert!(!has(&seen, "surprise party"));
    let pair_lane = party.space.lane(&roster.group);
    let sams_record = sam.store.0.lock().expect("not poisoned").clone();
    assert!(
        sams_record
            .knowledge
            .iter()
            .all(|op| op.unsigned().lane != pair_lane),
        "nothing from Mum and Dad's space is stored on Sam's computer"
    );
}

impl Computer {
    async fn short_code(&self) -> String {
        self.wait(|event| match event {
            GroupEvent::ShortCodeReady { code, .. } => Some(code),
            _ => None,
        })
        .await
    }

    async fn pictures(&self) -> sovra_core::group::ShortAuthString {
        self.wait(|event| match event {
            GroupEvent::Pairing(sovra_core::group::PairingStep::CodeReady(code)) => Some(code),
            _ => None,
        })
        .await
    }
}

async fn founded(net: &Arc<Network>, n: u8) -> Computer {
    let mum = Computer::start(net, n);
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    mum
}

fn dad_invite() -> GroupCommand {
    GroupCommand::ShowShortCode {
        kind: sovra_core::group::InviteKind::Person {
            name: "Dad".into(),
            role: Role::Member,
        },
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_same_room_code_joins_after_both_people_see_the_same_pictures() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 61).await;
    let dad = Computer::start(&net, 62);

    mum.send(dad_invite());
    let code = mum.short_code().await;
    assert_eq!(code.len(), 7, "shown as 123 456");
    dad.send(GroupCommand::JoinWithCode {
        code,
        computer_name: "Desktop".into(),
    });
    let on_dads = dad.pictures().await;
    let on_mums = mum.pictures().await;
    assert_eq!(on_dads, on_mums, "both screens show the same pictures");

    dad.send(GroupCommand::ConfirmCode { matches: true });
    mum.send(GroupCommand::ConfirmCode { matches: true });
    let joined = dad.roster(|state| state.admits(&dad.device)).await;
    assert_eq!(
        joined
            .owner_of(&dad.device)
            .map(|member| member.name.clone()),
        Some("Dad".into())
    );
    mum.roster(|state| state.admits(&dad.device)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_code_burns_it_and_a_no_on_the_pictures_admits_nobody() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 71).await;
    let stranger = Computer::start(&net, 72);
    let dad = Computer::start(&net, 73);

    mum.send(dad_invite());
    let code = mum.short_code().await;
    // A wrong code that happens to share the right one's hint, so it reaches Mum.
    let digits = sovra_core::group::normalise_code(&code).expect("six digits");
    let hint = sovra_core::group::code_hint(&digits);
    let wrong = (0..1_000_000u32)
        .map(|n| format!("{n:06}"))
        .find(|guess| *guess != digits && sovra_core::group::code_hint(guess) == hint)
        .expect("some other code shares the hint");
    stranger.send(GroupCommand::JoinWithCode {
        code: wrong,
        computer_name: "Unknown".into(),
    });
    stranger
        .wait(|event| matches!(event, GroupEvent::Problem(_)).then_some(()))
        .await;
    // One guess only: now even the right code no longer works.
    dad.send(GroupCommand::JoinWithCode {
        code,
        computer_name: "Desktop".into(),
    });
    dad.wait(|event| matches!(event, GroupEvent::Problem(_)).then_some(()))
        .await;

    // A fresh code, but Mum sees different pictures and says so.
    mum.send(dad_invite());
    let code = mum.short_code().await;
    dad.send(GroupCommand::JoinWithCode {
        code,
        computer_name: "Desktop".into(),
    });
    dad.pictures().await;
    mum.pictures().await;
    mum.send(GroupCommand::ConfirmCode { matches: false });
    dad.send(GroupCommand::ConfirmCode { matches: true });
    dad.wait(|event| {
        matches!(
            event,
            GroupEvent::Pairing(sovra_core::group::PairingStep::Failed(_))
        )
        .then_some(())
    })
    .await;
    mum.send(GroupCommand::Load);
    let roster = mum.roster(|state| state.name == "Family").await;
    assert!(
        !roster.admits(&dad.device),
        "nobody joins unless both say they match"
    );
    assert!(!roster.admits(&stranger.device));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shared_helper_and_schedule_reach_others_as_templates_to_copy() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 91).await;
    let dad = Computer::start(&net, 92);
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Desktop".into(),
    });
    dad.roster(|state| state.admits(&dad.device)).await;

    mum.send(GroupCommand::ShareTemplate {
        template: sovra_core::group::Template::Helper {
            name: "Gardener".into(),
            icon: "🌱".into(),
            role: "Garden helper".into(),
            tagline: "Knows our garden".into(),
            instructions: "Water the roses on Sundays.".into(),
            expertise: Vec::new(),
            personality: None,
        },
        with: None,
        space: None,
        request_id: None,
    });
    mum.send(GroupCommand::ShareTemplate {
        template: sovra_core::group::Template::Schedule {
            name: "Bin reminder".into(),
            cadence: "every Monday at 7pm".into(),
            prompt: "Remind us to put the bins out.".into(),
        },
        with: None,
        space: None,
        request_id: None,
    });
    let templates = dad
        .wait(|event| match event {
            GroupEvent::Templates(templates) if templates.len() == 2 => Some(templates),
            _ => None,
        })
        .await;
    assert!(
        templates
            .iter()
            .all(|shared| shared.shared_by == "Mum" && shared.is_latest())
    );
    assert!(
        templates
            .iter()
            .any(|shared| shared.template.body() == "Water the roses on Sundays.")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_computer_knows_which_others_are_online() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 101).await;
    let dad = Computer::start(&net, 102);
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Desktop".into(),
    });
    dad.roster(|state| state.admits(&dad.device)).await;

    // Admission is published before the joiner's catch-up finishes. Wait for its
    // completed sync so an in-flight join response cannot refresh Mum's presence
    // after the fixture switches Dad off.
    dad.wait(|event| match event {
        GroupEvent::Presence(seen) if seen.contains_key(&mum.device) => Some(()),
        _ => None,
    })
    .await;
    // Loaded discards any earlier queued presence snapshots; the next one reports
    // the completed sync requested here, rather than an earlier online timestamp.
    mum.send(GroupCommand::Load);
    mum.wait(|event| matches!(event, GroupEvent::Loaded { .. }).then_some(()))
        .await;
    let seen = mum
        .wait(|event| match event {
            GroupEvent::Presence(seen) if seen.contains_key(&dad.device) => Some(seen),
            _ => None,
        })
        .await;
    assert!(
        !seen.contains_key(&mum.device),
        "a computer does not list itself"
    );

    // Dad's computer goes off: it is no longer heard from.
    net.off.lock().expect("not poisoned").insert(dad.device);
    let before = seen[&dad.device];
    mum.send(GroupCommand::Load);
    mum.wait(|event| matches!(event, GroupEvent::Loaded { .. }).then_some(()))
        .await;
    let after = mum
        .wait(|event| match event {
            GroupEvent::Presence(seen) => Some(seen),
            _ => None,
        })
        .await;
    assert_eq!(
        after.get(&dad.device),
        Some(&before),
        "not refreshed while off"
    );
}

/// Stands in for a helping computer's AI.
struct EchoAi;

#[async_trait::async_trait]
impl sovra_core::group::WorkModel for EchoAi {
    async fn answer(
        &self,
        job: sovra_core::group::ChatJob,
        out: &(dyn for<'a> Fn(&'a str) + Send + Sync),
        _cancelled: &std::sync::atomic::AtomicBool,
    ) -> Result<(), sovra_core::group::WorkError> {
        assert!(job.turns.last().is_some_and(|turn| turn.from_person));
        out("Mum's computer says: ");
        out(job.turns.last().map_or("", |turn| turn.text.as_str()));
        Ok(())
    }
}

/// The whole streamed answer for `session` (pieces joined), or its error.
async fn reply(computer: &Computer, session: &str) -> Result<String, String> {
    tokio::time::timeout(WAIT, async {
        let mut text = String::new();
        loop {
            match computer.events.recv().await.expect("runtime running") {
                Event::AgentChunk {
                    session_id,
                    text: piece,
                } if session_id == session => {
                    text.push_str(&piece);
                }
                Event::AgentError {
                    session_id,
                    message,
                } if session_id == session => {
                    return Err(message);
                }
                Event::AgentCompleted { session_id } if session_id == session => {
                    return Ok(text);
                }
                _ => {}
            }
        }
    })
    .await
    .expect("a reply in time")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_without_ai_gets_its_answer_from_a_free_computer_in_the_group() {
    let net = Arc::new(Network::default());
    let mum = Computer::start_with(&net, 111, Some(Arc::new(EchoAi)));
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Desktop".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    let dad = Computer::start(&net, 112);
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Old laptop".into(),
    });
    dad.roster(|state| state.admits(&dad.device)).await;
    dad.send(GroupCommand::SetWork(sovra_core::group::WorkSettings {
        help_others: false,
        use_group: true,
    }));
    dad.wait(|event| match event {
        GroupEvent::Work { settings, .. } if settings.use_group => Some(()),
        _ => None,
    })
    .await;

    // Mum has not offered to help yet: Dad is told nobody is free.
    dad.client
        .send(Command::RunPrompt {
            context: Some(sovra_core::ConversationContext::default()),
            session_id: "before".into(),
            prompt: "What's for dinner?".into(),
        })
        .expect("accepted");
    assert!(reply(&dad, "before").await.is_err(), "nobody is free yet");

    mum.send(GroupCommand::SetWork(sovra_core::group::WorkSettings {
        help_others: true,
        use_group: false,
    }));
    mum.wait(|event| match event {
        GroupEvent::Work { settings, .. } if settings.help_others => Some(()),
        _ => None,
    })
    .await;
    dad.client
        .send(Command::RunPrompt {
            context: Some(sovra_core::ConversationContext::default()),
            session_id: "after".into(),
            prompt: "What's for dinner?".into(),
        })
        .expect("accepted");
    let answer = reply(&dad, "after").await.expect("answered");
    assert!(
        answer.contains("Mum's computer says: What's for dinner?"),
        "streamed in pieces and joined: {answer:?}"
    );
    let log = mum
        .wait(|event| match event {
            GroupEvent::Work { recent, .. } if !recent.is_empty() => Some(recent),
            _ => None,
        })
        .await;
    assert_eq!(log[0].asked_by, "Dad");
    assert_eq!(log[0].computer, "Old laptop");
    assert!(log[0].answered);
}

/// A slow helper AI: one word, then it keeps going until it is told to stop, and
/// reports how long the stop took to arrive.
struct SlowAi(async_channel::Sender<Duration>);

#[async_trait::async_trait]
impl sovra_core::group::WorkModel for SlowAi {
    async fn answer(
        &self,
        _job: sovra_core::group::ChatJob,
        out: &(dyn for<'a> Fn(&'a str) + Send + Sync),
        cancelled: &std::sync::atomic::AtomicBool,
    ) -> Result<(), sovra_core::group::WorkError> {
        out("Once upon a time ");
        let wrote = std::time::Instant::now();
        let mut stopped = None;
        for _ in 0..300 {
            if cancelled.load(std::sync::atomic::Ordering::SeqCst) {
                stopped = Some(wrote.elapsed());
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if let Some(after) = stopped {
            let _ = self.0.send(after).await;
        }
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_a_handed_off_chat_stops_the_helping_computer_within_a_second() {
    let net = Arc::new(Network::default());
    let (stops, stopped) = async_channel::bounded(1);
    let mum = Computer::start_with(&net, 121, Some(Arc::new(SlowAi(stops))));
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Desktop".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    let dad = Computer::start(&net, 122);
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Old laptop".into(),
    });
    dad.roster(|state| state.admits(&dad.device)).await;
    mum.send(GroupCommand::SetWork(sovra_core::group::WorkSettings {
        help_others: true,
        use_group: false,
    }));
    dad.send(GroupCommand::SetWork(sovra_core::group::WorkSettings {
        help_others: false,
        use_group: true,
    }));
    for computer in [&mum, &dad] {
        computer
            .wait(|event| match event {
                GroupEvent::Work { settings, .. } if settings.help_others || settings.use_group => {
                    Some(())
                }
                _ => None,
            })
            .await;
    }

    dad.client
        .send(Command::RunPrompt {
            context: Some(sovra_core::ConversationContext::default()),
            session_id: "story".into(),
            prompt: "Tell me a long story".into(),
        })
        .expect("accepted");
    // The first words arrive while the helper is still writing…
    tokio::time::timeout(WAIT, async {
        loop {
            if let Event::AgentChunk { session_id, text } =
                dad.events.recv().await.expect("runtime running")
                && session_id == "story"
            {
                assert!(text.contains("Once upon a time"));
                return;
            }
        }
    })
    .await
    .expect("streamed words");
    // …and pressing Stop on Dad's computer stops Mum's AI.
    dad.client
        .send(Command::InterruptSession {
            session_id: "story".into(),
        })
        .expect("accepted");
    let after = tokio::time::timeout(WAIT, stopped.recv())
        .await
        .expect("the helper was told to stop")
        .expect("reported");
    assert!(
        after < Duration::from_millis(1_500),
        "stopped {after:?} after writing"
    );
}

/// Start and join take the group-facing name they already ask for.
/// Neither command carries an email or a password, and neither waits for a login.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn starting_and_joining_a_group_needs_no_password_account() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 91);
    let dad = Computer::start(&net, 92);
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Kitchen".into(),
    });
    let started = mum.roster(|state| state.name == "Family").await;
    assert!(
        started.people.values().any(|person| person.name == "Mum"),
        "the group-facing name was not kept"
    );
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Dad's desktop".into(),
    });
    let joined = dad.roster(|state| state.people.len() == 2).await;
    let names: Vec<_> = joined
        .people
        .values()
        .map(|person| person.name.as_str())
        .collect();
    assert!(names.contains(&"Mum"), "{names:?}");
    assert!(names.contains(&"Dad"), "{names:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_person_alone_can_leave_and_start_a_different_group() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 91);
    mum.send(GroupCommand::Create {
        name: "Practice group".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Practice group").await;
    mum.send(GroupCommand::Leave);
    mum.wait(|event| matches!(event, GroupEvent::LeftGroup).then_some(()))
        .await;
    assert_eq!(mum.store.0.lock().expect("not poisoned").group, None);
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    let state = mum.roster(|state| state.name == "Family").await;
    assert!(state.admits(&mum.device));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_shares_are_not_visible_or_saved_by_a_later_retry() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 71);
    mum.send(GroupCommand::Create {
        name: "Storage failure test".into(),
        your_name: "Mum".into(),
        computer_name: "Laptop".into(),
    });
    mum.roster(|state| state.name == "Storage failure test")
        .await;
    let commands = [
        GroupCommand::Share {
            text: "Keep this draft".into(),
            about: Vec::new(),
            with: None,
        },
        GroupCommand::ShareArtifact {
            title: "Keep this document".into(),
            kind: sovra_core::artifacts::ArtifactKind::Document,
            language: String::new(),
            content: "Words that must not disappear".into(),
            new_version_of: None,
            local_id: String::new(),
            with: None,
            space: None,
            request_id: None,
        },
    ];
    for command in &commands {
        mum.store.1.store(true, std::sync::atomic::Ordering::SeqCst);
        mum.send(command.clone());
        mum.wait(|event| match event {
            GroupEvent::Problem(problem) if problem.message().contains("test disk is full") => {
                Some(())
            }
            _ => None,
        })
        .await;
        // Loaded is a barrier after the failed command; inspect its following snapshot.
        mum.send(GroupCommand::Load);
        mum.wait(|event| matches!(event, GroupEvent::Loaded { .. }).then_some(()))
            .await;
        assert_eq!(mum.knowledge(|_| true).await, Vec::<SharedDetail>::new());
        assert_eq!(mum.artifacts(|_| true).await, Vec::<SharedArtifact>::new());
        let saved = mum.store.0.lock().expect("not poisoned");
        assert_eq!(
            saved.knowledge,
            Vec::<sovra_core::group::KnowledgeOp>::new()
        );
        assert_eq!(
            saved.audit,
            Vec::<sovra_core::swarm::ledger::LedgerEntry>::new()
        );
    }
    mum.store
        .1
        .store(false, std::sync::atomic::Ordering::SeqCst);
    for command in commands {
        mum.send(command);
    }
    assert_eq!(
        mum.knowledge(|items| items.len() == 1).await[0].text,
        "Keep this draft"
    );
    assert_eq!(
        &*mum.artifacts(|items| items.len() == 1).await[0].content,
        "Words that must not disappear"
    );
    let saved = mum.store.0.lock().expect("not poisoned");
    assert_eq!(
        saved.audit.len(),
        2,
        "failed shares must not enter the history"
    );
}

use sovra_core::group::ContentHash;
use sovra_core::swarm::learn::scavenger::{GridSettings, GridSyncer};

/// Counts assignments. `work` is the learner; the coordinator must not call it.
struct CountingEngine {
    assignments: Arc<std::sync::atomic::AtomicU64>,
    learner_calls: Arc<std::sync::atomic::AtomicU64>,
    /// Whether `work` returns a well-formed result that changes nothing,
    /// standing in for a real learner on a helping computer.
    helpful: bool,
    /// How long handing out a packet takes, in milliseconds (zero: no time).
    slow_assign: Arc<std::sync::atomic::AtomicU64>,
}

impl CountingEngine {
    fn new() -> Arc<Self> {
        Self::build(false)
    }

    fn helpful() -> Arc<Self> {
        Self::build(true)
    }

    fn build(helpful: bool) -> Arc<Self> {
        Arc::new(Self {
            assignments: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            learner_calls: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            helpful,
            slow_assign: Arc::default(),
        })
    }

    fn assigned(&self) -> u64 {
        self.assignments.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn learned(&self) -> u64 {
        self.learner_calls.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl TrainingEngine for CountingEngine {
    fn hardware(&self) -> HardwareInfo {
        HardwareInfo::default()
    }

    fn create(
        &self,
        plan: &TrainingPlan,
        text: &str,
        base: Option<&[u8]>,
        run: ContentHash,
    ) -> Result<Box<dyn TrainingSession>, TrainingError> {
        if base.is_some() {
            return Err(TrainingError::InvalidModel);
        }
        Ok(Box::new(LeaseSession::start(
            plan.summary(Architecture::STARTER, text.len()),
            text,
            run,
            self.assignments.clone(),
            self.slow_assign.clone(),
        )?))
    }

    fn inspect(&self, model: &[u8]) -> Result<ModelFacts, TrainingError> {
        inspect_model(model)
    }

    fn generate(&self, _: &[u8], _: &str, _: u16, _: u32, _: u64) -> Result<String, TrainingError> {
        Err(TrainingError::InvalidModel)
    }

    /// Goes on with the saved rounds. What the helpers were still working on is given out
    /// again.
    fn restore(&self, checkpoint: &[u8]) -> Result<Box<dyn TrainingSession>, TrainingError> {
        let saved: serde_json::Value =
            serde_json::from_slice(checkpoint).map_err(|_| TrainingError::InvalidCheckpoint)?;
        let plan = serde_json::from_value(saved["plan"].clone())
            .map_err(|_| TrainingError::InvalidCheckpoint)?;
        let mut session = LeaseSession::start(
            plan,
            saved["text"].as_str().unwrap_or_default(),
            ContentHash::of(b"a run that was reopened"),
            self.assignments.clone(),
            self.slow_assign.clone(),
        )?;
        session.rounds_before = saved["rounds"].as_u64().unwrap_or_default();
        Ok(Box::new(session))
    }

    fn work(&self, task: TrainingTask, worker: DeviceId) -> Result<TrainingResult, TrainingError> {
        self.learner_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if !self.helpful {
            return Err(TrainingError::InvalidWork);
        }
        task.parameters(worker)?;
        Ok(zero_result(&task))
    }
}

struct LeaseBatch {
    lease: sovra_core::swarm::learn::scavenger::WorkLease,
    tokens: u32,
    cursor_before: usize,
    cursor_after: usize,
}

struct LeaseSession {
    plan: TrainingPlanSummary,
    text: String,
    cursor: usize,
    /// Rounds from before the run was reopened.
    rounds_before: u64,
    grid: GridSyncer,
    pending: BTreeMap<u64, LeaseBatch>,
    assignments: Arc<std::sync::atomic::AtomicU64>,
    slow_assign: Arc<std::sync::atomic::AtomicU64>,
}

impl LeaseSession {
    fn start(
        plan: TrainingPlanSummary,
        text: &str,
        run: ContentHash,
        assignments: Arc<std::sync::atomic::AtomicU64>,
        slow_assign: Arc<std::sync::atomic::AtomicU64>,
    ) -> Result<Self, TrainingError> {
        let grid = GridSyncer::new(
            run,
            vec![0.0; BYTE_MODEL_PARAMETERS],
            GridSettings {
                local_steps: 4,
                ..GridSettings::default()
            },
        )
        .map_err(|_| TrainingError::Step)?;
        Ok(Self {
            plan,
            text: text.to_owned(),
            cursor: 0,
            rounds_before: 0,
            grid,
            pending: BTreeMap::new(),
            assignments,
            slow_assign,
        })
    }
}

impl TrainingSession for LeaseSession {
    fn advance(&mut self, _: u64) -> Result<(), TrainingError> {
        // These tests isolate received work from local background progress: a
        // local round takes a moment and changes nothing.
        let started = std::time::Instant::now();
        let round = Duration::from_millis(5);
        while started.elapsed() < round {
            std::thread::park_timeout(round.saturating_sub(started.elapsed()));
        }
        Ok(())
    }

    fn plan(&self) -> TrainingPlanSummary {
        self.plan.clone()
    }

    fn metrics(&self) -> Option<MetricPoint> {
        None
    }

    fn sample(&self) -> Option<(u32, String)> {
        None
    }

    fn repeat_check(&self) -> Option<sovra_core::training::RepeatCheck> {
        None
    }

    fn export(&self) -> Result<Vec<u8>, TrainingError> {
        encode_model(
            &ModelHeader {
                base: BaseModel::Starter,
                architecture: Architecture::STARTER,
                rounds: self.progress().rounds,
                tokens: self.grid.tokens(),
                loss_milli: None,
                check_loss_milli: None,
            },
            self.grid.params(),
        )
    }

    fn progress(&self) -> TrainingProgress {
        TrainingProgress {
            rounds: u32::try_from(self.rounds_before + self.grid.round()).unwrap_or(u32::MAX),
            total_rounds: 10_000,
            tokens: self.grid.tokens(),
            loss_milli: None,
        }
    }

    fn checkpoint(&self) -> Result<Vec<u8>, TrainingError> {
        serde_json::to_vec(&serde_json::json!({
            "rounds": self.rounds_before + self.grid.round(),
            "next_lease": self.grid.next_lease(),
            "plan": self.plan,
            "text": self.text,
        }))
        .map_err(|_| TrainingError::Step)
    }

    fn abandon(&mut self, worker: DeviceId) {
        let id = self
            .pending
            .iter()
            .find(|(_, batch)| batch.lease.worker == worker)
            .map(|(id, _)| *id);
        if let Some(id) = id
            && let Some(batch) = self.pending.remove(&id)
            && self.cursor == batch.cursor_after
        {
            self.cursor = batch.cursor_before;
        }
        self.grid.release(worker);
    }

    fn assign(&mut self, worker: DeviceId, now_ms: u64) -> Result<TrainingTask, TrainingError> {
        if self.progress().is_complete() {
            return Err(TrainingError::InvalidWork);
        }
        self.assignments
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let slow =
            Duration::from_millis(self.slow_assign.load(std::sync::atomic::Ordering::SeqCst));
        let started = std::time::Instant::now();
        while started.elapsed() < slow {
            std::thread::park_timeout(slow.saturating_sub(started.elapsed()));
        }
        self.abandon(worker);
        let cursor_before = self.cursor;
        let start = if self.text.len() - self.cursor < 2 {
            self.text[..self.cursor]
                .char_indices()
                .next_back()
                .map_or(0, |(index, _)| index)
        } else {
            self.cursor
        };
        let mut end = (start + 512).min(self.text.len());
        while !self.text.is_char_boundary(end) {
            end -= 1;
        }
        let lease = self
            .grid
            .issue(worker, now_ms)
            .map_err(|_| TrainingError::InvalidWork)?;
        self.pending
            .retain(|_, batch| self.grid.has_lease(&batch.lease));
        let task = TrainingTask {
            recipe: TrainingRecipe::ByteBigramV1,
            lease,
            model: encode_parameters(self.grid.params(), Architecture::STARTER)?,
            text: self.text[start..end].to_owned(),
            starts: Vec::new(),
        };
        let cursor_after = if end == self.text.len() {
            0
        } else {
            self.text[..end]
                .char_indices()
                .next_back()
                .map_or(end, |(index, _)| index)
        };
        self.cursor = cursor_after;
        self.pending.insert(
            task.lease.id,
            LeaseBatch {
                lease: task.lease.clone(),
                tokens: task.expected_tokens()?,
                cursor_before,
                cursor_after,
            },
        );
        Ok(task)
    }

    fn merge(
        &mut self,
        result: TrainingResult,
        worker: DeviceId,
        now_ms: u64,
    ) -> Result<(), TrainingError> {
        let Some(batch) = self.pending.get(&result.lease.id) else {
            return Err(TrainingError::InvalidWork);
        };
        if batch.lease != result.lease || batch.tokens != result.tokens {
            return Err(TrainingError::InvalidWork);
        }
        let contribution = result.contribution(worker, Architecture::STARTER)?;
        self.grid
            .merge(std::slice::from_ref(&contribution), now_ms)
            .map_err(|_| TrainingError::InvalidWork)?;
        self.pending.remove(&result.lease.id);
        Ok(())
    }
}

impl Computer {
    async fn training(&self, pred: impl Fn(&TrainingState) -> bool) -> TrainingState {
        tokio::time::timeout(WAIT, async {
            loop {
                if let Event::Training(TrainingEvent(state)) =
                    self.events.recv().await.expect("runtime running")
                    && pred(&state)
                {
                    return *state;
                }
            }
        })
        .await
        .expect("training state in time")
    }
}

fn read_saved(path: &str) -> (u64, u64) {
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).expect("saved training")).expect("json");
    (
        value["rounds"].as_u64().expect("rounds"),
        value["next_lease"].as_u64().expect("next lease"),
    )
}

fn refusal(response: PeerResponse) -> sovra_core::group::Refusal {
    match response {
        PeerResponse::Refused { reason } => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

async fn ask_training(
    net: &Arc<Network>,
    from: DeviceId,
    to: DeviceId,
    group: sovra_core::group::GroupId,
    work: TrainingPeerRequest,
) -> Result<PeerResponse, TransportError> {
    let transport = LoopTransport {
        me: from,
        net: net.clone(),
        closed: tokio::sync::Notify::new(),
        cipher: Arc::new(FakeCipher {
            me: from,
            next: std::sync::atomic::AtomicU64::new(0),
        }),
    };
    transport
        .request(
            &PeerAddress {
                device: to,
                relay: None,
                addrs: vec!["loopback".into()],
            },
            PeerRequest::Training { group, work },
        )
        .await
}

struct TrainedFamily {
    _dir: tempfile::TempDir,
    net: Arc<Network>,
    mum: Computer,
    dad: Computer,
    outsider: Computer,
    group: sovra_core::group::GroupId,
    engine: Arc<CountingEngine>,
    paused: TrainingState,
    rounds: u64,
    next_lease: u64,
    assignments: u64,
}

impl TrainedFamily {
    async fn start(n: u8) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine = CountingEngine::new();
        let net = Arc::new(Network::default());
        let mum = Computer::open(
            &net,
            n,
            None,
            Arc::new(MemoryStore::default()),
            Some(TrainingConfig {
                engine: engine.clone(),
                directory: dir.path().join("training"),
                outlets: None,
                tuner: None,
            }),
        );
        mum.send(GroupCommand::Create {
            name: "Family".into(),
            your_name: "Mum".into(),
            computer_name: "Laptop".into(),
        });
        mum.roster(|state| state.name == "Family").await;
        mum.send(GroupCommand::InvitePerson {
            name: "Dad".into(),
            role: Role::Member,
        });
        let link = mum.link().await;
        let dad = Computer::start(&net, n + 1);
        dad.send(GroupCommand::Join {
            link,
            computer_name: "Dad's desktop".into(),
        });
        let roster = mum.roster(|state| state.people.len() == 2).await;
        let outsider = Computer::start(&net, n + 2);
        mum.client
            .send(Command::Training(TrainingCommand::Start(Box::new(
                training_plan(None),
            ))))
            .expect("start");
        mum.training(|state| state.phase == TrainingPhase::Running)
            .await;
        mum.client
            .send(Command::Training(TrainingCommand::Pause))
            .expect("pause");
        let paused = mum
            .training(|state| state.phase == TrainingPhase::Paused)
            .await;
        let path = paused.saved_at.clone().expect("saved path");
        let (rounds, next_lease) = read_saved(&path);
        assert_eq!(rounds, u64::from(paused.progress.rounds));
        Self {
            _dir: dir,
            net,
            mum,
            dad,
            outsider,
            group: roster.group,
            assignments: engine.assignments.load(std::sync::atomic::Ordering::SeqCst),
            engine,
            paused,
            rounds,
            next_lease,
        }
    }

    fn saved(&self) -> (u64, u64) {
        read_saved(self.paused.saved_at.as_ref().expect("saved path"))
    }

    async fn share(&mut self) {
        self.mum
            .client
            .send(Command::Training(TrainingCommand::Start(Box::new(
                training_plan(Some(self.group)),
            ))))
            .expect("share selected text");
        self.paused = self
            .mum
            .training(|state| {
                state.phase == TrainingPhase::Running && state.sharing == Some(self.group)
            })
            .await;
        (self.rounds, self.next_lease) = self.saved();
        self.assignments = self
            .engine
            .assignments
            .load(std::sync::atomic::Ordering::SeqCst);
    }

    async fn ask(&self, from: DeviceId, work: TrainingPeerRequest) -> PeerResponse {
        ask_training(&self.net, from, self.mum.device, self.group, work)
            .await
            .expect("delivered")
    }
}

/// The Starter model on the built-in sample; `group` is the one explicit
/// choice that lets that group's computers be given pieces of the text.
fn training_plan(group: Option<sovra_core::group::GroupId>) -> TrainingPlan {
    let mut plan = TrainingPlan::recommended(&HardwareInfo::default(), group);
    plan.base = sovra_core::training::TrainingBase::Fresh(BaseModel::Starter);
    plan.settings = sovra_core::training::TrainingSettings::recommended(
        sovra_core::training::TrainingPreset::Balanced,
        Architecture::STARTER,
        sovra_core::training::SAMPLE_TEXT.len(),
        &HardwareInfo::default(),
    );
    plan.group = group;
    plan
}

fn unavailable(response: &PeerResponse) -> bool {
    matches!(
        response,
        PeerResponse::Training {
            work: TrainingPeerResponse::Unavailable
        }
    )
}

fn zero_result(task: &TrainingTask) -> TrainingResult {
    TrainingResult {
        lease: task.lease.clone(),
        tokens: task.expected_tokens().expect("token count"),
        pseudo_gradient: encode_parameters(
            &vec![0.0; BYTE_MODEL_PARAMETERS],
            Architecture::STARTER,
        )
        .expect("gradient"),
    }
}

fn rejected(response: &PeerResponse) -> bool {
    matches!(
        response,
        PeerResponse::Training {
            work: TrainingPeerResponse::Rejected
        }
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn group_training_help_starts_off_and_only_a_matching_update_is_saved() {
    let mut family = TrainedFamily::start(81).await;
    assert!(!family.mum.store.0.lock().expect("store").help_train);

    assert_eq!(
        refusal(
            family
                .ask(family.outsider.device, TrainingPeerRequest::Work)
                .await
        ),
        sovra_core::group::Refusal::NotAMember
    );
    assert_eq!(
        refusal(
            ask_training(
                &family.net,
                family.dad.device,
                family.mum.device,
                sovra_core::group::GroupId([8; 32]),
                TrainingPeerRequest::Work,
            )
            .await
            .expect("delivered")
        ),
        sovra_core::group::Refusal::WrongGroup
    );
    // Nothing but an explicit start with the group opens a run: a member is
    // told there is nothing to help with, and learns nothing about the run.
    for request in [TrainingPeerRequest::Work, TrainingPeerRequest::Status] {
        let response = family.ask(family.dad.device, request).await;
        assert!(unavailable(&response), "{response:?}");
    }

    family.mum.send(GroupCommand::SetFederated(
        sovra_core::group::FederatedSettings {
            answer: true,
            ask: false,
            ..sovra_core::group::FederatedSettings::default()
        },
    ));
    family
        .mum
        .wait(|event| match event {
            GroupEvent::Federated { settings, .. } if settings.answer => Some(()),
            _ => None,
        })
        .await;
    family
        .mum
        .send(GroupCommand::SetWork(sovra_core::group::WorkSettings {
            help_others: true,
            use_group: false,
        }));
    family
        .mum
        .wait(|event| match event {
            GroupEvent::Work { settings, .. } if settings.help_others => Some(()),
            _ => None,
        })
        .await;
    // Nothing but an explicit start with the group opens a run: a member is
    // told there is nothing to help with, and learns nothing about the run.
    for request in [TrainingPeerRequest::Work, TrainingPeerRequest::Status] {
        let response = family.ask(family.dad.device, request).await;
        assert!(unavailable(&response), "{response:?}");
    }
    assert_eq!(
        family
            .engine
            .assignments
            .load(std::sync::atomic::Ordering::SeqCst),
        family.assignments
    );
    assert_eq!(
        family
            .engine
            .learner_calls
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert_eq!(family.saved(), (family.rounds, family.next_lease));
    assert!(!family.mum.store.0.lock().expect("store").help_train);

    // "Help the group train" lends this computer's processor to others. It
    // never opens this computer's own run, paused or running.
    family.mum.send(GroupCommand::SetTrainingHelp(true));
    family
        .mum
        .wait(|event| matches!(event, GroupEvent::TrainingHelp(true)).then_some(()))
        .await;
    assert!(family.mum.store.0.lock().expect("store").help_train);
    let response = family
        .ask(family.dad.device, TrainingPeerRequest::Work)
        .await;
    assert!(
        unavailable(&response),
        "a general permission does not expose a paused local-only run: {response:?}"
    );
    family
        .mum
        .client
        .send(Command::Training(TrainingCommand::Resume))
        .expect("resume");
    let local = family
        .mum
        .training(|state| state.phase == TrainingPhase::Running)
        .await;
    assert_eq!(local.sharing, None);
    for request in [TrainingPeerRequest::Work, TrainingPeerRequest::Status] {
        let response = family.ask(family.dad.device, request).await;
        assert!(
            unavailable(&response),
            "a general permission does not expose a running local-only run: {response:?}"
        );
    }
    assert_eq!(
        family
            .engine
            .assignments
            .load(std::sync::atomic::Ordering::SeqCst),
        family.assignments
    );
    family
        .mum
        .client
        .send(Command::Training(TrainingCommand::Pause))
        .expect("pause");
    family
        .mum
        .training(|state| state.phase == TrainingPhase::Paused)
        .await;
    assert_eq!(family.saved(), (family.rounds, family.next_lease));
    family.share().await;

    // Only now can a member see what is being trained, and only a member.
    let status = family
        .ask(family.dad.device, TrainingPeerRequest::Status)
        .await;
    let PeerResponse::Training {
        work: TrainingPeerResponse::Running(summary),
    } = status
    else {
        panic!("expected the shared run's summary, got {status:?}");
    };
    assert_eq!(summary.base, BaseModel::Starter);
    assert_eq!(summary.name, training_plan(None).name);
    assert_eq!(
        refusal(
            family
                .ask(family.outsider.device, TrainingPeerRequest::Status)
                .await
        ),
        sovra_core::group::Refusal::NotAMember
    );

    let assigned = family
        .ask(family.dad.device, TrainingPeerRequest::Work)
        .await;
    let PeerResponse::Training {
        work: TrainingPeerResponse::Assigned(task),
    } = assigned
    else {
        panic!("expected one assignment, got {assigned:?}");
    };
    assert_eq!(task.lease.worker, family.dad.device);
    assert!(task.parameters(family.dad.device).is_ok());
    assert!(task.parameters(DeviceId([9; 32])).is_err());
    assert_eq!(
        family
            .engine
            .assignments
            .load(std::sync::atomic::Ordering::SeqCst),
        family.assignments + 1
    );
    assert_eq!(
        family
            .engine
            .learner_calls
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    let (rounds, leased) = family.saved();
    assert_eq!(rounds, family.rounds);
    assert!(leased > family.next_lease);

    let good = zero_result(&task);
    let mut changed_worker = good.clone();
    changed_worker.lease.worker = DeviceId([9; 32]);
    let mut short = good.clone();
    let mut short_bytes = short.pseudo_gradient.0.to_vec();
    short_bytes.pop();
    short.pseudo_gradient = sovra_core::group::Bytes::from(short_bytes);
    let mut non_finite = good.clone();
    let mut nf_bytes = non_finite.pseudo_gradient.0.to_vec();
    nf_bytes[..4].copy_from_slice(&f32::NAN.to_le_bytes());
    non_finite.pseudo_gradient = sovra_core::group::Bytes::from(nf_bytes);
    let mut wrong_tokens = good.clone();
    wrong_tokens.tokens = wrong_tokens.tokens.saturating_add(1);
    let mut changed_model = good.clone();
    changed_model.lease.base_model = ContentHash::of(b"changed-model");
    for bad in [
        changed_worker,
        short,
        non_finite,
        wrong_tokens,
        changed_model,
    ] {
        let response = family
            .ask(
                family.dad.device,
                TrainingPeerRequest::Submit(Box::new(bad)),
            )
            .await;
        assert!(rejected(&response), "{response:?}");
        assert_eq!(family.saved(), (rounds, leased));
    }

    let accepted = family
        .ask(
            family.dad.device,
            TrainingPeerRequest::Submit(Box::new(good.clone())),
        )
        .await;
    let PeerResponse::Training {
        work: TrainingPeerResponse::Accepted(progress),
    } = accepted
    else {
        panic!("expected the matching update to be saved, got {accepted:?}");
    };
    assert_eq!(u64::from(progress.rounds), rounds + 1);
    assert_eq!(family.saved().0, rounds + 1);
    // The owner's page shows who helped and how much.
    let helped = family.mum.training(|state| state.helped_rounds == 1).await;
    let dad = helped
        .group(family.group)
        .expect("group")
        .peers
        .iter()
        .find(|peer| peer.device == family.dad.device)
        .expect("dad is listed");
    assert_eq!((dad.rounds, dad.helping), (1, false));
    assert_eq!(helped.phase, TrainingPhase::Running);
    let replay = family
        .ask(
            family.dad.device,
            TrainingPeerRequest::Submit(Box::new(good)),
        )
        .await;
    assert!(rejected(&replay), "{replay:?}");
    assert_eq!(family.saved().0, rounds + 1);
    assert_eq!(
        family
            .engine
            .learner_calls
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    // A helper's bad updates never paused the owner's run.
    let running = family
        .mum
        .training(|state| state.phase == TrainingPhase::Running)
        .await;
    assert_eq!(running.error, None);

    // The owner takes the grant back: the run carries on, and nothing more
    // leaves this computer.
    let before = family
        .engine
        .assignments
        .load(std::sync::atomic::Ordering::SeqCst);
    family
        .mum
        .client
        .send(Command::Training(TrainingCommand::StopSharing))
        .expect("stop sharing");
    let private = family.mum.training(|state| state.sharing.is_none()).await;
    assert_eq!(private.phase, TrainingPhase::Running);
    for request in [TrainingPeerRequest::Work, TrainingPeerRequest::Status] {
        let response = family.ask(family.dad.device, request).await;
        assert!(unavailable(&response), "{response:?}");
    }
    assert_eq!(
        family
            .engine
            .assignments
            .load(std::sync::atomic::Ordering::SeqCst),
        before
    );
}

/// A helper that stops waiting while its packet is still being made ready never
/// got it: the packet is taken back, and the helper is not made to wait as one
/// that takes packets and returns none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_packet_nobody_waited_for_is_taken_back() {
    let mut family = TrainedFamily::start(101).await;
    family.share().await;
    // From here on what the page is told names the group's computers, so a
    // packet a helper holds shows up in it.
    family
        .mum
        .client
        .send(Command::Training(TrainingCommand::Load))
        .expect("load");
    family.mum.training(|state| !state.groups.is_empty()).await;
    let holds_a_packet = |state: &TrainingState| {
        state
            .groups
            .iter()
            .flat_map(|group| &group.peers)
            .any(|peer| peer.helping)
    };
    let slow = family.engine.slow_assign.clone();
    slow.store(400, std::sync::atomic::Ordering::SeqCst);
    // More than the three unreturned packets a helper is allowed.
    for attempt in 1..=4u64 {
        let before = family.engine.assigned();
        let gave_up = tokio::time::timeout(
            Duration::from_millis(100),
            family.ask(family.dad.device, TrainingPeerRequest::Work),
        )
        .await;
        assert!(gave_up.is_err(), "the helper stopped waiting");
        // The packet is still made, and then has nobody to go to.
        tokio::time::timeout(WAIT, async {
            while family.engine.assigned() == before {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("packet {attempt} was made"));
        // The page hears of the packet once it is made and again once it is
        // taken back. How long that takes depends on the disk and on what else
        // the computer is doing, so wait for the news, not for a fixed time:
        // reading too early finds the packet still held, and asking again too
        // early finds the run still busy with the last one.
        family.mum.training(holds_a_packet).await;
        family
            .mum
            .client
            .send(Command::Training(TrainingCommand::Load))
            .expect("load");
        family
            .mum
            .training(|state| !state.groups.is_empty() && !holds_a_packet(state))
            .await;
    }
    slow.store(0, std::sync::atomic::Ordering::SeqCst);
    // Only what the page is told from now on: earlier news is from the moment
    // each packet was made, before it turned out nobody was waiting.
    family.mum.forget_events_so_far();
    family
        .mum
        .client
        .send(Command::Training(TrainingCommand::Load))
        .expect("load");
    let state = family.mum.training(|state| !state.groups.is_empty()).await;
    assert!(
        state
            .groups
            .iter()
            .flat_map(|group| &group.peers)
            .all(|peer| !peer.helping),
        "nobody holds a packet"
    );
    let response = family
        .ask(family.dad.device, TrainingPeerRequest::Work)
        .await;
    assert!(
        matches!(
            response,
            PeerResponse::Training {
                work: TrainingPeerResponse::Assigned(_)
            }
        ),
        "the helper is still given work: {response:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_training_helper_does_not_change_the_saved_run() {
    let mut family = TrainedFamily::start(91).await;
    family.share().await;
    let first = family
        .ask(family.dad.device, TrainingPeerRequest::Work)
        .await;
    let PeerResponse::Training {
        work: TrainingPeerResponse::Assigned(first),
    } = first
    else {
        panic!("expected an assignment, got {first:?}");
    };
    let (rounds, leased) = family.saved();
    assert_eq!(rounds, family.rounds);
    assert!(leased > family.next_lease);

    family
        .net
        .off
        .lock()
        .expect("off")
        .insert(family.dad.device);
    assert!(
        ask_training(
            &family.net,
            family.dad.device,
            family.mum.device,
            family.group,
            TrainingPeerRequest::Work,
        )
        .await
        .is_err(),
        "a switched-off computer cannot deliver an update"
    );
    assert_eq!(family.saved(), (rounds, leased));

    family
        .net
        .off
        .lock()
        .expect("off")
        .remove(&family.dad.device);
    let again = family
        .ask(family.dad.device, TrainingPeerRequest::Work)
        .await;
    let PeerResponse::Training {
        work: TrainingPeerResponse::Assigned(again),
    } = again
    else {
        panic!("expected the same interval again, got {again:?}");
    };
    assert_eq!(again.text, first.text);
    assert!(again.lease.id > first.lease.id);
    assert_eq!(family.saved().0, rounds);

    let accepted = family
        .ask(
            family.dad.device,
            TrainingPeerRequest::Submit(Box::new(zero_result(&again))),
        )
        .await;
    let PeerResponse::Training {
        work: TrainingPeerResponse::Accepted(progress),
    } = accepted
    else {
        panic!("expected the later update to be saved, got {accepted:?}");
    };
    assert_eq!(u64::from(progress.rounds), rounds + 1);
    let stale = family
        .ask(
            family.dad.device,
            TrainingPeerRequest::Submit(Box::new(zero_result(&first))),
        )
        .await;
    assert!(rejected(&stale), "{stale:?}");
    assert_eq!(family.saved().0, rounds + 1);

    // A computer that keeps taking work and never returns any is made to wait:
    // each packet costs the owner a save.
    let before = family
        .engine
        .assignments
        .load(std::sync::atomic::Ordering::SeqCst);
    for _ in 0..3 {
        let taken = family
            .ask(family.dad.device, TrainingPeerRequest::Work)
            .await;
        assert!(
            matches!(
                taken,
                PeerResponse::Training {
                    work: TrainingPeerResponse::Assigned(_)
                }
            ),
            "{taken:?}"
        );
    }
    let refused = family
        .ask(family.dad.device, TrainingPeerRequest::Work)
        .await;
    assert!(unavailable(&refused), "{refused:?}");
    assert_eq!(
        family
            .engine
            .assignments
            .load(std::sync::atomic::Ordering::SeqCst),
        before + 3
    );
    assert_eq!(
        family
            .engine
            .learner_calls
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
}

#[path = "groups/training_together.rs"]
mod training_together;

mod training_two_groups;

mod named_group;

#[path = "groups/live_projects.rs"]
mod live_projects;

#[path = "groups/answers.rs"]
mod answers;

#[path = "groups/chats.rs"]
mod chats;

// ---- groups across the internet --------------------------------------------

impl Computer {
    async fn invites(
        &self,
        pred: impl Fn(&[sovra_core::group::PendingInvite]) -> bool,
    ) -> Vec<sovra_core::group::PendingInvite> {
        self.wait(|event| match event {
            GroupEvent::Invites(invites) if pred(&invites) => Some(invites),
            _ => None,
        })
        .await
    }

    async fn problem(&self) -> sovra_core::group::GroupProblem {
        self.wait(|event| match event {
            GroupEvent::Problem(problem) => Some(problem),
            _ => None,
        })
        .await
    }
}

/// What the page sends: the command, with the group it is for.
fn in_group(group: sovra_core::group::GroupId, command: GroupCommand) -> GroupCommand {
    GroupCommand::In {
        group,
        command: Box::new(command),
    }
}

fn invite(name: &str) -> GroupCommand {
    GroupCommand::InvitePerson {
        name: name.into(),
        role: Role::Member,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_sent_far_away_works_after_a_restart_and_stops_when_cancelled() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 81).await;
    mum.send(invite("Dad"));
    let link = mum.link().await;
    let waiting = mum.invites(|invites| invites.len() == 1).await;
    assert_eq!(waiting[0].who(), "Dad");
    assert_eq!(
        mum.store.0.lock().expect("not poisoned").invites.len(),
        1,
        "an unused invite is saved"
    );

    // Mum's computer is switched off overnight. Dad uses yesterday's link.
    let store = mum.store.clone();
    mum.switch_off().await;
    let mum = Computer::restart(&net, 81, store);
    mum.send(GroupCommand::Load);
    mum.invites(|invites| invites.len() == 1).await;
    let dad = Computer::start(&net, 82);
    dad.send(GroupCommand::Join {
        link: link.clone(),
        computer_name: "Desktop".into(),
    });
    dad.roster(|state| state.people.len() == 2).await;
    mum.invites(<[_]>::is_empty).await;

    // The link for an invite that is still waiting can be shown again, and a
    // cancelled invite lets nobody in.
    mum.send(invite("Gran"));
    let first = mum.link().await;
    let waiting = mum.invites(|invites| invites.len() == 1).await;
    mum.send(GroupCommand::ShowInvite { id: waiting[0].id });
    assert_eq!(mum.link().await, first, "the same invite, shown again");
    mum.send(GroupCommand::CancelInvite { id: waiting[0].id });
    mum.invites(<[_]>::is_empty).await;
    assert!(
        mum.store
            .0
            .lock()
            .expect("not poisoned")
            .invites
            .iter()
            .all(|saved| saved.used),
        "a cancelled invite is not kept"
    );
    let gran = Computer::start(&net, 83);
    gran.send(GroupCommand::Join {
        link: first,
        computer_name: "Tablet".into(),
    });
    assert_eq!(
        gran.problem().await,
        sovra_core::group::GroupProblem::BadInvite
    );
    mum.send(GroupCommand::ShowInvite { id: waiting[0].id });
    assert!(matches!(
        mum.problem().await,
        sovra_core::group::GroupProblem::Other(_)
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn joining_keeps_trying_until_the_inviting_computer_is_back_and_can_be_stopped() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 84).await;
    mum.send(invite("Dad"));
    let dads_link = mum.link().await;
    mum.send(invite("Gran"));
    let grans_link = mum
        .wait(|event| match event {
            GroupEvent::InviteReady { link, .. } if link != dads_link => Some(link),
            _ => None,
        })
        .await;

    // Mum's computer is switched off when the others paste their links.
    net.off.lock().expect("not poisoned").insert(mum.device);
    let dad = Computer::start(&net, 85);
    let gran = Computer::start(&net, 86);
    for (computer, link) in [(&dad, dads_link), (&gran, grans_link)] {
        computer.send(GroupCommand::Join {
            link,
            computer_name: "Far away".into(),
        });
        let waiting = computer
            .wait(|event| match event {
                GroupEvent::JoinWaiting(Some(waiting)) => Some(waiting),
                _ => None,
            })
            .await;
        assert_eq!(waiting.inviter_name, "Mum");
        assert_eq!(waiting.group_name, "Family");
        assert_eq!(waiting.tries, 1);
    }

    // Gran changes her mind; Dad leaves his computer trying.
    gran.send(GroupCommand::CancelPairing);
    gran.wait(|event| {
        matches!(
            event,
            GroupEvent::Pairing(sovra_core::group::PairingStep::Cancel)
        )
        .then_some(())
    })
    .await;

    // Mum switches her computer on: Dad joins by himself, Gran does not.
    net.off.lock().expect("not poisoned").remove(&mum.device);
    dad.roster(|state| state.people.len() == 2).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        gran.store.0.lock().expect("not poisoned").group,
        None,
        "a stopped join never joins later"
    );
    assert_eq!(
        mum.invites(|invites| invites.len() == 1).await[0].who(),
        "Gran",
        "the invite nobody used is still waiting"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_cannot_say_where_another_computer_is_found() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 87).await;
    mum.send(invite("Dad"));
    let link = mum.link().await;
    let dad = Computer::start(&net, 88);
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Desktop".into(),
    });
    let family = dad.roster(|state| state.people.len() == 2).await;

    let handler = net
        .handlers
        .lock()
        .expect("not poisoned")
        .get(&mum.device)
        .cloned()
        .expect("mum listening");
    for (device, relay) in [
        (DeviceId([99; 32]), "https://elsewhere.example"),
        (dad.device, "https://dads-relay.example"),
    ] {
        let response = handler
            .handle(
                dad.device,
                PeerRequest::Sync {
                    group: family.group,
                    membership: BTreeSet::new(),
                    knowledge: BTreeSet::new(),
                    from: PeerAddress {
                        device,
                        relay: Some(relay.into()),
                        addrs: Vec::new(),
                    },
                },
            )
            .await;
        assert!(matches!(response, PeerResponse::Synced { .. }));
    }
    // The next save shows what Mum's computer kept.
    mum.send(GroupCommand::Share {
        text: "The bins go out on Tuesday".into(),
        about: Vec::new(),
        with: None,
    });
    mum.knowledge(|details| has(details, "The bins go out on Tuesday"))
        .await;
    // Dad's own word about himself is kept (his next catch-up may refresh it);
    // his word about anyone else never is.
    let kept = mum.store.0.lock().expect("not poisoned").addresses.clone();
    assert_eq!(
        kept.iter()
            .map(|address| address.device)
            .collect::<Vec<_>>(),
        [dad.device]
    );
    assert!(
        kept.iter()
            .all(|address| address.relay.as_deref() != Some("https://elsewhere.example"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_screen_hears_how_this_computer_is_connected_and_check_now_catches_up() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 89).await;
    mum.send(GroupCommand::CheckNow);
    let network = mum
        .wait(|event| match event {
            GroupEvent::Network(network) if network.checked_at.is_some() => Some(network),
            _ => None,
        })
        .await;
    assert_eq!(network.reach, sovra_core::group::Reachability::Anywhere);
    assert!(!network.checking);
    assert!(network.routes.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_name_is_asked_for_and_never_uses_up_the_invite() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 91).await;

    // An invite for nobody in particular could never let anyone in.
    mum.send(invite("   "));
    assert!(matches!(
        mum.problem().await,
        sovra_core::group::GroupProblem::Other(words) if words.starts_with("Type their name first")
    ));

    mum.send(invite("Dad"));
    let link = mum.link().await;
    mum.invites(|invites| invites.len() == 1).await;

    // Dad forgets to name his computer: he is told, and nothing is sent.
    let dad = Computer::start(&net, 92);
    dad.send(GroupCommand::Join {
        link: link.clone(),
        computer_name: String::new(),
    });
    assert!(matches!(
        dad.problem().await,
        sovra_core::group::GroupProblem::Other(words)
            if words.starts_with("Give this computer a name first")
    ));

    // An older Sovra that sends the blank name anyway is refused, and the link
    // is still good afterwards.
    let parsed = sovra_core::group::JoinLink::parse(&link, sovra_core::Timestamp(0))
        .expect("a link Sovra made");
    let handler = net
        .handlers
        .lock()
        .expect("not poisoned")
        .get(&mum.device)
        .cloned()
        .expect("mum listening");
    let response = handler
        .handle(
            dad.device,
            PeerRequest::Join {
                group: parsed.group,
                proof: sovra_core::group::invite_proof(
                    &parsed.secret,
                    &sovra_core::group::join_transcript(&mum.device, &dad.device, &parsed.group),
                ),
                person: sovra_core::group::PersonId([92; 32]),
                person_name: "Dad".into(),
                computer_name: " ".into(),
                from: PeerAddress {
                    device: dad.device,
                    relay: None,
                    addrs: Vec::new(),
                },
            },
        )
        .await;
    assert_eq!(
        response,
        PeerResponse::Refused {
            reason: sovra_core::group::Refusal::Malformed
        }
    );
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Desktop".into(),
    });
    dad.roster(|state| state.people.len() == 2).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_document_on_its_way_is_not_sent_again_by_a_catch_up() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 93).await;
    mum.send(invite("Dad"));
    let link = mum.link().await;
    let dad = Computer::start(&net, 94);
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Desktop".into(),
    });
    let family = dad.roster(|state| state.people.len() == 2).await;
    mum.roster(|state| state.people.len() == 2).await;

    let handler = net
        .handlers
        .lock()
        .expect("not poisoned")
        .get(&mum.device)
        .cloned()
        .expect("mum listening");
    let catch_up = || PeerRequest::Sync {
        group: family.group,
        membership: BTreeSet::new(),
        knowledge: BTreeSet::new(),
        from: PeerAddress {
            device: dad.device,
            relay: None,
            addrs: vec!["loopback".into()],
        },
    };
    let shared_ops = |response: PeerResponse| match response {
        PeerResponse::Synced { knowledge, .. } => knowledge.len(),
        other => panic!("unexpected answer: {other:?}"),
    };
    let before = shared_ops(handler.handle(dad.device, catch_up()).await);

    // Mum shares a note; on a slow connection it is still on its way to Dad.
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    *net.slow_pushes.lock().expect("not poisoned") = Some(gate.clone());
    mum.send(GroupCommand::Share {
        text: "The long family letter".into(),
        about: Vec::new(),
        with: None,
    });
    mum.knowledge(|details| has(details, "The long family letter"))
        .await;

    // Dad's computer catches up meanwhile. Mum's does not send a second copy
    // beside the first.
    let everything = shared_ops(handler.handle(dad.device, catch_up()).await);
    assert_eq!(everything, before, "nothing on its way is offered again");

    // The first copy arrives; from then on a catch-up offers it as usual.
    gate.add_permits(64);
    dad.knowledge(|details| has(details, "The long family letter"))
        .await;
    *net.slow_pushes.lock().expect("not poisoned") = None;
    let mut after = everything;
    for _ in 0..50 {
        after = shared_ops(handler.handle(dad.device, catch_up()).await);
        if after > everything {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        after > everything,
        "once it has arrived, a catch-up offers the note as usual"
    );
}

/// Dad's computer asks for what it is missing at the very moment Mum's saves something new
/// for him. What Mum's sends by itself is on its way from the moment anyone can see it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_catch_up_that_waits_while_something_is_shared_is_not_handed_it_too() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 95).await;
    mum.send(invite("Dad"));
    let link = mum.link().await;
    let dad = Computer::start(&net, 96);
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Desktop".into(),
    });
    let family = dad.roster(|state| state.people.len() == 2).await;
    mum.roster(|state| state.people.len() == 2).await;
    let handler = net
        .handlers
        .lock()
        .expect("not poisoned")
        .get(&mum.device)
        .cloned()
        .expect("mum listening");
    let offered = {
        let (group, dad) = (family.group, dad.device);
        move || {
            let handler = handler.clone();
            async move {
                let request = PeerRequest::Sync {
                    group,
                    membership: BTreeSet::new(),
                    knowledge: BTreeSet::new(),
                    from: PeerAddress {
                        device: dad,
                        relay: None,
                        addrs: vec!["loopback".into()],
                    },
                };
                match handler.handle(dad, request).await {
                    PeerResponse::Synced { knowledge, .. } => knowledge.len(),
                    other => panic!("unexpected answer: {other:?}"),
                }
            }
        }
    };
    let before = offered().await;

    // Nothing Mum's computer sends arrives, so all of it stays on its way.
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    *net.slow_pushes.lock().expect("not poisoned") = Some(gate.clone());
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut asking = tokio::task::JoinSet::new();
    for _ in 0..3 {
        let (offered, done) = (offered.clone(), done.clone());
        asking.spawn(async move {
            let mut most = 0;
            while !done.load(std::sync::atomic::Ordering::SeqCst) {
                most = most.max(offered().await);
            }
            most
        });
    }
    for note in ["The first letter", "The second letter", "The third letter"] {
        mum.send(GroupCommand::Share {
            text: note.into(),
            about: Vec::new(),
            with: None,
        });
        mum.knowledge(|details| has(details, note)).await;
    }
    done.store(true, std::sync::atomic::Ordering::SeqCst);
    for most in asking.join_all().await {
        assert_eq!(most, before, "a second copy was handed out");
    }

    // They arrive once, and are there.
    gate.add_permits(64);
    dad.knowledge(|details| has(details, "The third letter"))
        .await;
}

// ---- several groups on one computer ------------------------------------------

impl Computer {
    async fn groups(
        &self,
        pred: impl Fn(&[sovra_core::group::GroupSummary]) -> bool,
    ) -> Vec<sovra_core::group::GroupSummary> {
        let remembered = self.memberships.lock().expect("not poisoned").take();
        if let Some(groups) = remembered
            && pred(&groups)
        {
            return groups;
        }
        let groups = self
            .wait(|event| match event {
                GroupEvent::Memberships(groups) if pred(&groups) => Some(groups),
                _ => None,
            })
            .await;
        *self.memberships.lock().expect("not poisoned") = None;
        groups
    }
}

fn scripted_computer() -> (
    Computer,
    async_channel::Receiver<Command>,
    async_channel::Sender<Event>,
) {
    let (client, commands, events) = Client::loopback();
    let computer = Computer {
        device: DeviceId([201; 32]),
        events: client.events(),
        client,
        store: Arc::default(),
        more: Arc::default(),
        memberships: Mutex::default(),
        downloads: tempfile::tempdir().expect("temporary Downloads"),
    };
    (computer, commands, events)
}

fn scripted_memberships(name: &str) -> GroupEvent {
    GroupEvent::Memberships(vec![sovra_core::group::GroupSummary {
        group: sovra_core::group::GroupId([202; 32]),
        name: name.into(),
        people: 1,
        you: "Mum".into(),
        shown: true,
        new: 0,
        role: Role::Admin,
        can_share: true,
        can_borrow_ai: false,
        online_peers: 0,
        total_peers: 0,
        circles: Vec::new(),
        others: Vec::new(),
    }])
}

#[tokio::test(start_paused = true)]
async fn group_fixture_keeps_memberships_received_before_or_after_the_roster() {
    for memberships_first in [true, false] {
        let (computer, _commands, events) = scripted_computer();
        let mut incoming = vec![
            scripted_memberships("Family"),
            GroupEvent::Loaded {
                this_computer: computer.device,
                group: None,
            },
        ];
        if !memberships_first {
            incoming.reverse();
        }
        for event in incoming {
            events.try_send(Event::Group(Box::new(event))).unwrap();
        }
        computer
            .wait(|event| matches!(event, GroupEvent::Loaded { .. }).then_some(()))
            .await;
        assert_eq!(
            names(&computer.groups(|groups| groups.len() == 1).await),
            [("Family", true)]
        );
    }
}

#[tokio::test(start_paused = true)]
async fn group_fixture_does_not_reuse_memberships_after_a_command_or_forgetting() {
    for send_command in [true, false] {
        let (computer, _commands, events) = scripted_computer();
        for event in [
            scripted_memberships("Before"),
            GroupEvent::Loaded {
                this_computer: computer.device,
                group: None,
            },
        ] {
            events.try_send(Event::Group(Box::new(event))).unwrap();
        }
        computer
            .wait(|event| matches!(event, GroupEvent::Loaded { .. }).then_some(()))
            .await;
        if send_command {
            computer.send(GroupCommand::Load);
        } else {
            computer.forget_events_so_far();
        }
        events
            .try_send(Event::Group(Box::new(scripted_memberships("After"))))
            .unwrap();
        assert_eq!(
            names(&computer.groups(|groups| groups.len() == 1).await),
            [("After", true)]
        );
    }
}

fn names(groups: &[sovra_core::group::GroupSummary]) -> Vec<(&str, bool)> {
    groups
        .iter()
        .map(|group| (group.name.as_str(), group.shown))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_can_be_in_several_groups_and_keeps_them_apart() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 101).await;
    // Dad already runs a group of his own for work.
    let dad = Computer::start(&net, 102);
    dad.send(GroupCommand::Create {
        name: "Work".into(),
        your_name: "David".into(),
        computer_name: "Office PC".into(),
    });
    let work = dad.roster(|state| state.name == "Work").await.group;
    assert_eq!(
        names(&dad.groups(|groups| groups.len() == 1).await),
        [("Work", true)]
    );

    // Mum's link adds a second group beside it; nothing has to be left first.
    mum.send(invite("Dad"));
    let link = mum.link().await;
    dad.send(GroupCommand::Join {
        link: link.clone(),
        computer_name: "Office PC".into(),
    });
    let family = dad.roster(|state| state.name == "Family").await.group;
    let both = dad
        .groups(|groups| groups.len() == 2 && groups.iter().any(|g| g.name == "Family" && g.shown))
        .await;
    assert_eq!(names(&both), [("Work", false), ("Family", true)]);
    assert_eq!(both[1].you, "Dad");
    assert_eq!(both[0].you, "David");
    // The same link again is refused here, without troubling Mum's computer.
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Office PC".into(),
    });
    assert_eq!(
        dad.problem().await,
        sovra_core::group::GroupProblem::Other("This computer is already in that group.".into())
    );

    // A note for the family, and one for work sent without leaving the page.
    dad.send(in_group(
        family,
        GroupCommand::Share {
            text: "Football practice moved to Thursday".into(),
            about: Vec::new(),
            with: None,
        },
    ));
    mum.knowledge(|details| has(details, "Football practice moved to Thursday"))
        .await;
    dad.send(GroupCommand::In {
        group: work,
        command: Box::new(GroupCommand::Share {
            text: "Payroll runs on the 25th".into(),
            about: Vec::new(),
            with: None,
        }),
    });
    let told = dad
        .wait(|event| match event {
            GroupEvent::Shared {
                group, group_name, ..
            } if group == work => Some(group_name),
            _ => None,
        })
        .await;
    assert_eq!(told, "Work");

    // Each group shows only its own notes, and Mum never hears the work one.
    dad.send(GroupCommand::Switch { group: work });
    let at_work = dad
        .knowledge(|details| has(details, "Payroll runs on the 25th"))
        .await;
    assert!(!has(&at_work, "Football practice moved to Thursday"));
    assert_eq!(
        names(
            &dad.groups(|groups| groups.iter().any(|g| g.name == "Work" && g.shown))
                .await
        ),
        [("Work", true), ("Family", false)]
    );
    // While Work is on screen, the family group still receives what Mum shares.
    mum.send(GroupCommand::Share {
        text: "Dinner is at seven".into(),
        about: Vec::new(),
        with: None,
    });
    mum.knowledge(|details| has(details, "Dinner is at seven"))
        .await;
    // The list says something new is waiting there.
    let waiting = dad
        .groups(|groups| groups.iter().any(|g| g.name == "Family" && g.new > 0))
        .await;
    assert_eq!(waiting[1].label(), "Family · 2 people · 1 new");
    assert_eq!(waiting[0].new, 0);
    dad.send(GroupCommand::Switch { group: family });
    let at_home = dad
        .knowledge(|details| has(details, "Dinner is at seven"))
        .await;
    assert!(has(&at_home, "Football practice moved to Thursday"));
    assert!(!has(&at_home, "Payroll runs on the 25th"));
    let mums = mum.store.0.lock().expect("not poisoned").clone();
    assert!(
        mums.knowledge
            .iter()
            .all(|op| op.unsigned().group == family),
        "nothing from Work ever reached Mum's computer"
    );

    // Switched off and on again: both groups are still there.
    let (store, more) = (dad.store.clone(), dad.more.clone());
    dad.switch_off().await;
    let dad = Computer::restart_all(&net, 102, store, more);
    dad.send(GroupCommand::Load);
    assert_eq!(
        names(&dad.groups(|groups| groups.len() == 2).await),
        [("Work", false), ("Family", true)],
        "it opens on the group looked at last, with nothing counted as new"
    );

    // Leaving one group leaves the other untouched and puts it on screen.
    dad.send(GroupCommand::Switch { group: work });
    dad.roster(|state| state.name == "Work").await;
    dad.send(in_group(work, GroupCommand::Leave));
    assert_eq!(
        names(&dad.groups(|groups| groups.len() == 1).await),
        [("Family", true)]
    );
    dad.send(GroupCommand::Load);
    dad.roster(|state| state.name == "Family" && state.people.len() == 2)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn starting_another_group_can_be_abandoned_and_a_stranger_to_a_group_is_refused() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 103).await;
    mum.groups(|groups| groups.len() == 1).await;

    // "Start or join another group" shows the choice again; going back to the
    // group gives the empty place up.
    mum.send(GroupCommand::StartAnother);
    mum.wait(|event| matches!(event, GroupEvent::Loaded { group: None, .. }).then_some(()))
        .await;
    assert_eq!(
        names(&mum.groups(|groups| groups.iter().all(|g| !g.shown)).await),
        [("Family", false)]
    );
    let family = mum
        .store
        .0
        .lock()
        .expect("not poisoned")
        .group
        .expect("founded");
    mum.send(GroupCommand::Switch { group: family });
    mum.roster(|state| state.name == "Family").await;
    assert_eq!(
        names(&mum.groups(|groups| groups.iter().any(|g| g.shown)).await),
        [("Family", true)]
    );
    assert!(
        mum.more
            .0
            .lock()
            .expect("not poisoned")
            .iter()
            .all(|store| store.0.lock().expect("not poisoned").group.is_none()),
        "the abandoned place holds no group"
    );

    // A request about a group this computer is not in is refused at the door.
    let handler = net
        .handlers
        .lock()
        .expect("not poisoned")
        .get(&mum.device)
        .cloned()
        .expect("mum listening");
    let response = handler
        .handle(
            DeviceId([104; 32]),
            PeerRequest::Push {
                group: sovra_core::group::GroupId([9; 32]),
                membership: Vec::new(),
                knowledge: Vec::new(),
            },
        )
        .await;
    assert_eq!(
        response,
        PeerResponse::Refused {
            reason: sovra_core::group::Refusal::WrongGroup
        }
    );
    mum.send(GroupCommand::In {
        group: sovra_core::group::GroupId([9; 32]),
        command: Box::new(GroupCommand::CheckNow),
    });
    assert_eq!(
        mum.problem().await,
        sovra_core::group::GroupProblem::Other(
            "This computer isn't in that group any more.".into()
        )
    );
}

fn invite_as(name: &str, role: Role) -> GroupCommand {
    GroupCommand::InvitePerson {
        name: name.into(),
        role,
    }
}

async fn joined(net: &Arc<Network>, n: u8, link: String, people: usize) -> Computer {
    let computer = Computer::start(net, n);
    computer.send(GroupCommand::Join {
        link,
        computer_name: format!("Computer {n}"),
    });
    computer.roster(|state| state.people.len() == people).await;
    computer
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_contributor_adds_what_the_family_reads_and_a_viewer_only_reads() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 91).await;
    mum.send(invite_as("Grandad", Role::Viewer));
    let grandad = joined(&net, 92, mum.link().await, 2).await;
    mum.send(invite_as("Babysitter", Role::Contributor));
    let babysitter = joined(&net, 93, mum.link().await, 3).await;
    let roles = mum.roster(|state| state.people.len() == 3).await;
    assert_eq!(roles.role_of(&grandad.device), Some(Role::Viewer));
    assert_eq!(roles.role_of(&babysitter.device), Some(Role::Contributor));

    mum.send(GroupCommand::Share {
        text: "The spare key is under the blue pot".into(),
        about: Vec::new(),
        with: None,
    });
    grandad.knowledge(|details| has(details, "blue pot")).await;
    let holders = lane_keys(&mum.store);
    assert_eq!(holders.len(), 1);
    assert!(
        !holders[0].1.contains(&babysitter.device),
        "the babysitter never gets the family's key"
    );

    babysitter.send(GroupCommand::Share {
        text: "Milk is running low".into(),
        about: Vec::new(),
        with: None,
    });
    let own = babysitter.knowledge(|details| has(details, "Milk")).await;
    assert!(!has(&own, "blue pot"));
    mum.knowledge(|details| has(details, "Milk")).await;
    grandad.knowledge(|details| has(details, "Milk")).await;
    // Catching up still brings the babysitter nothing of the family's.
    babysitter.send(GroupCommand::CheckNow);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let saved =
        serde_json::to_string(&*babysitter.store.0.lock().expect("not poisoned")).expect("encodes");
    let mums_ops = mum.store.0.lock().expect("not poisoned").knowledge.len();
    let babysitters_ops = babysitter
        .store
        .0
        .lock()
        .expect("not poisoned")
        .knowledge
        .len();
    assert!(babysitters_ops < mums_ops, "{saved}");

    grandad.send(GroupCommand::Share {
        text: "Grandad was here".into(),
        about: Vec::new(),
        with: None,
    });
    assert!(matches!(
        grandad.problem().await,
        sovra_core::group::GroupProblem::Other(_) | sovra_core::group::GroupProblem::NotAllowed
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_admin_lets_someone_in_while_the_inviting_computer_is_off() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 94).await;
    mum.send(invite_as("Dad", Role::Admin));
    let dad = joined(&net, 95, mum.link().await, 2).await;
    mum.roster(|state| state.people.len() == 2).await;

    mum.send(invite_as("Grandad", Role::Viewer));
    let link = mum.link().await;
    let parsed =
        sovra_core::group::JoinLink::parse(&link, sovra_core::Timestamp(0)).expect("a valid link");
    assert_eq!(
        parsed.backups,
        vec![dad.device],
        "the link names Dad's computer"
    );
    // Dad's computer holds Mum's invite too.
    tokio::time::timeout(WAIT, async {
        while !dad
            .store
            .0
            .lock()
            .expect("not poisoned")
            .invites
            .iter()
            .any(|saved| saved.issuer == Some(mum.device))
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Dad holds the invite");

    // Mum's computer is switched off; Dad's notices on its next catch-up.
    net.off.lock().expect("not poisoned").insert(mum.device);
    // Dad's screen still has events queued from joining and from the catch-up
    // that followed it, which ran while Mum was on. Only a catch-up that starts
    // from here on can have missed her; one is never run beside another, so
    // the next "checking" is one that began after she was switched off.
    dad.forget_events_so_far();
    dad.send(GroupCommand::CheckNow);
    // This catch-up starting, then ending: only then has Mum missed it.
    dad.wait(|event| match event {
        GroupEvent::Network(network) if network.checking => Some(()),
        _ => None,
    })
    .await;
    dad.wait(|event| match event {
        GroupEvent::Network(network) if !network.checking => Some(()),
        _ => None,
    })
    .await;

    let grandad = joined(&net, 96, link.clone(), 3).await;
    let roster = dad.roster(|state| state.people.len() == 3).await;
    assert_eq!(roster.role_of(&grandad.device), Some(Role::Viewer));

    // Mum comes back: she gets Grandad, and her copy of the link is spent.
    net.off.lock().expect("not poisoned").remove(&mum.device);
    mum.send(GroupCommand::CheckNow);
    mum.roster(|state| state.people.len() == 3).await;
    mum.invites(<[_]>::is_empty).await;
    let again = Computer::start(&net, 97);
    again.send(GroupCommand::Join {
        link,
        computer_name: "Someone else".into(),
    });
    assert_eq!(
        again.problem().await,
        sovra_core::group::GroupProblem::InviteUsed
    );
}

type Tries = Arc<Mutex<Vec<Option<String>>>>;

/// A computer whose group start fails with `NoKeychain` until `unlocked`, and
/// that remembers the relay each start was asked for.
fn start_flaky(
    net: &Arc<Network>,
    n: u8,
    unlocked: Arc<std::sync::atomic::AtomicBool>,
    tries: Tries,
    network: Option<std::path::PathBuf>,
) -> (Client, async_channel::Receiver<Event>) {
    let device = DeviceId([n; 32]);
    let transport: Arc<dyn GroupTransport> = Arc::new(LoopTransport {
        me: device,
        net: net.clone(),
        closed: tokio::sync::Notify::new(),
        cipher: Arc::new(FakeCipher {
            me: device,
            next: std::sync::atomic::AtomicU64::new(0),
        }),
    });
    let client = sovra_runtime::start_with_services(
        "group-test",
        AgentConfig::default(),
        RuntimeServices {
            groups: Some(GroupServices {
                transport: Box::new(move |relay| {
                    tries.lock().expect("not poisoned").push(relay);
                    let ready = unlocked.load(std::sync::atomic::Ordering::SeqCst);
                    let transport = transport.clone();
                    Box::pin(async move {
                        if ready {
                            Ok(transport)
                        } else {
                            Err(sovra_core::group::GroupProblem::NoKeychain)
                        }
                    })
                }),
                store: Arc::new(MemoryStore::default()),
                qr: None,
                helper_model: None,
                more: None,
                network,
                blobs_dir: None,
                downloads: None,
            }),
            ..RuntimeServices::default()
        },
    )
    .expect("runtime starts");
    let events = client.events();
    (client, events)
}

async fn next_group(
    events: &async_channel::Receiver<Event>,
    mut pred: impl FnMut(GroupEvent) -> Option<GroupEvent>,
) -> GroupEvent {
    tokio::time::timeout(WAIT, async {
        loop {
            if let Event::Group(event) = events.recv().await.expect("runtime running")
                && let Some(found) = pred(*event)
            {
                return found;
            }
        }
    })
    .await
    .expect("expected group event in time")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn groups_say_why_they_cannot_start_and_start_after_try_again() {
    let net = Arc::new(Network::default());
    let unlocked = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let tries: Tries = Arc::default();
    let (client, events) = start_flaky(&net, 98, unlocked.clone(), tries.clone(), None);
    client
        .send(Command::Group(GroupCommand::Load))
        .expect("accepted");
    let said = next_group(&events, |event| {
        matches!(event, GroupEvent::Unavailable(_)).then_some(event)
    })
    .await;
    assert_eq!(
        said,
        GroupEvent::Unavailable(sovra_core::group::GroupProblem::NoKeychain)
    );
    client
        .send(Command::Group(GroupCommand::InviteComputer))
        .expect("accepted");
    let said = next_group(&events, |event| {
        matches!(event, GroupEvent::Problem(_)).then_some(event)
    })
    .await;
    assert_eq!(
        said,
        GroupEvent::Problem(sovra_core::group::GroupProblem::NoKeychain)
    );
    // The person unlocks the keychain and presses Try again.
    unlocked.store(true, std::sync::atomic::Ordering::SeqCst);
    client
        .send(Command::Group(GroupCommand::Load))
        .expect("accepted");
    next_group(&events, |event| {
        matches!(event, GroupEvent::Loaded { .. }).then_some(event)
    })
    .await;
    assert!(tries.lock().expect("not poisoned").len() >= 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_without_groups_says_so_instead_of_waiting() {
    let client = sovra_runtime::start_with_services(
        "group-test",
        AgentConfig::default(),
        RuntimeServices::default(),
    )
    .expect("runtime starts");
    let events = client.events();
    client
        .send(Command::Group(GroupCommand::Load))
        .expect("accepted");
    let said = next_group(&events, |event| {
        matches!(event, GroupEvent::Unavailable(_)).then_some(event)
    })
    .await;
    assert!(matches!(
        said,
        GroupEvent::Unavailable(sovra_core::group::GroupProblem::Other(_))
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn your_own_relay_is_checked_kept_and_used_from_the_next_start() {
    let dir = std::env::temp_dir().join(format!(
        "sovra-relay-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos())
    ));
    let file = dir.join("network.json");
    let net = Arc::new(Network::default());
    let unlocked = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let tries: Tries = Arc::default();
    let relay_of = |event: GroupEvent| match event {
        GroupEvent::Relay(_) => Some(event),
        _ => None,
    };
    {
        let (client, events) = start_flaky(
            &net,
            99,
            unlocked.clone(),
            tries.clone(),
            Some(file.clone()),
        );
        client
            .send(Command::Group(GroupCommand::Load))
            .expect("accepted");
        assert_eq!(next_group(&events, relay_of).await, GroupEvent::Relay(None));
        client
            .send(Command::Group(GroupCommand::SetRelay {
                relay: "http://relay.example.com".into(),
            }))
            .expect("accepted");
        let said = next_group(&events, |event| {
            matches!(event, GroupEvent::Problem(_)).then_some(event)
        })
        .await;
        assert!(matches!(said, GroupEvent::Problem(_)));
        assert!(!file.exists(), "a refused address is never kept");
        client
            .send(Command::Group(GroupCommand::SetRelay {
                relay: " relay.example.com ".into(),
            }))
            .expect("accepted");
        assert_eq!(
            next_group(&events, relay_of).await,
            GroupEvent::Relay(Some("https://relay.example.com/".into()))
        );
        drop(client);
    }
    let saved = std::fs::read_to_string(&file).expect("kept");
    assert!(saved.contains("https://relay.example.com/"));
    let (client, events) = start_flaky(&net, 99, unlocked, tries.clone(), Some(file.clone()));
    client
        .send(Command::Group(GroupCommand::Load))
        .expect("accepted");
    assert_eq!(
        next_group(&events, relay_of).await,
        GroupEvent::Relay(Some("https://relay.example.com/".into()))
    );
    assert_eq!(
        tries
            .lock()
            .expect("not poisoned")
            .last()
            .cloned()
            .flatten(),
        Some("https://relay.example.com/".to_owned()),
        "the next start uses it"
    );
    client
        .send(Command::Group(GroupCommand::SetRelay {
            relay: String::new(),
        }))
        .expect("accepted");
    assert_eq!(next_group(&events, relay_of).await, GroupEvent::Relay(None));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_saved_group_that_cannot_be_read_is_kept_and_said_and_read_again_later() {
    let net = Arc::new(Network::default());
    let store = {
        let mum = founded(&net, 71).await;
        let store = mum.store.clone();
        mum.switch_off().await;
        store
    };
    let saved = store.0.lock().expect("not poisoned").clone();
    assert!(saved.group.is_some());
    let saves = store.2.saves.load(std::sync::atomic::Ordering::SeqCst);

    // The file is there but cannot be read on this start.
    store
        .2
        .unreadable
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let mum = Computer::restart(&net, 71, store.clone());
    let unreadable = |problem: &sovra_core::group::GroupProblem| matches!(problem, sovra_core::group::GroupProblem::Other(text) if text.contains("couldn't be read"));
    assert!(unreadable(&mum.problem().await), "the person is told");
    // Nothing may be built on top of it either.
    mum.send(GroupCommand::InviteComputer);
    assert!(unreadable(&mum.problem().await));
    mum.send(GroupCommand::SetFederated(
        sovra_core::group::FederatedSettings::default(),
    ));
    assert!(unreadable(&mum.problem().await));
    assert_eq!(
        *store.0.lock().expect("not poisoned"),
        saved,
        "what was saved is untouched"
    );
    assert_eq!(
        store.2.saves.load(std::sync::atomic::Ordering::SeqCst),
        saves,
        "nothing was written over it"
    );
    assert_eq!(store.2.removes.load(std::sync::atomic::Ordering::SeqCst), 0);

    // The disk answers again: opening Groups reads the group back.
    store
        .2
        .unreadable
        .store(false, std::sync::atomic::Ordering::SeqCst);
    mum.send(GroupCommand::Load);
    mum.roster(|state| state.name == "Family").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_unreadable_group_among_several_is_never_tidied_away() {
    let net = Arc::new(Network::default());
    let (store, more) = {
        let dad = founded(&net, 72).await;
        dad.send(GroupCommand::StartAnother);
        dad.send(GroupCommand::Create {
            name: "Work".into(),
            your_name: "David".into(),
            computer_name: "Office PC".into(),
        });
        dad.groups(|groups| groups.len() == 2).await;
        let saved = (dad.store.clone(), dad.more.clone());
        dad.switch_off().await;
        saved
    };
    let work = more.0.lock().expect("not poisoned")[0].clone();
    let saved = work.0.lock().expect("not poisoned").clone();
    assert!(saved.group.is_some());
    work.2
        .unreadable
        .store(true, std::sync::atomic::Ordering::SeqCst);

    let dad = Computer::restart_all(&net, 72, store, more);
    // The readable group is shown; the other is not listed, and not given up.
    assert_eq!(
        names(&dad.groups(|groups| !groups.is_empty()).await),
        [("Family", true)]
    );
    dad.send(GroupCommand::CheckNow);
    dad.wait(|event| match event {
        GroupEvent::Network(network) if network.checked_at.is_some() => Some(()),
        _ => None,
    })
    .await;
    assert_eq!(work.2.removes.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(*work.0.lock().expect("not poisoned"), saved);

    // Once it can be read again, opening Groups brings it back.
    work.2
        .unreadable
        .store(false, std::sync::atomic::Ordering::SeqCst);
    dad.send(GroupCommand::Load);
    dad.groups(|groups| groups.len() == 2).await;
    assert_eq!(work.2.removes.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_join_whose_answer_was_lost_still_gets_in_on_the_next_try() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 73).await;
    mum.send(invite_as("Grandad", Role::Viewer));
    let link = mum.link().await;
    net.lose_next_joined
        .store(true, std::sync::atomic::Ordering::SeqCst);
    // Mum's computer lets Grandad in, but its answer never reaches him. His
    // computer asks again with the same link and is told the same thing,
    // instead of "that invite was already used" for ever.
    let grandad = joined(&net, 74, link, 2).await;
    let roster = mum.roster(|state| state.people.len() == 2).await;
    assert_eq!(roster.role_of(&grandad.device), Some(Role::Viewer));
    assert_eq!(
        roster
            .people
            .values()
            .map(|member| member.devices.len())
            .sum::<usize>(),
        2,
        "one Grandad, not two"
    );
}

/// The sender is looking at Work. A private family project must remain bound
/// to the same two people even when its revision or the roster changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn project_publication_targets_a_background_group_and_refuses_stale_or_wider_copies() {
    use sovra_core::group::Space;
    use sovra_core::projects::{ProjectAudience, ProjectPublication, SHARED_PROJECT};
    async fn publish(sender: &Computer, copy: &ProjectPublication) -> bool {
        sender.send(GroupCommand::Project(Box::new(copy.clone())));
        sender
            .wait(|event| match event {
                GroupEvent::ProjectResult { group, id, result }
                    if group == copy.audience.id && id == copy.id =>
                {
                    Some(result.is_ok())
                }
                _ => None,
            })
            .await
    }

    let net = Arc::new(Network::default());
    let mum = founded(&net, 151).await;
    mum.send(invite("Dad"));
    let dad = joined(&net, 152, mum.link().await, 2).await;
    let before = mum.roster(|roster| roster.admits(&dad.device)).await;
    let stale = ProjectAudience::of(&before, &mum.device).unwrap();
    mum.send(invite_as("Sam", Role::Viewer));
    let sam = joined(&net, 153, mum.link().await, 3).await;
    let roster = mum.roster(|r| r.admits(&sam.device)).await;
    let audience = ProjectAudience::of(&roster, &mum.device).unwrap();
    let pair = Space::pair(
        audience.person,
        roster.owner_of(&dad.device).unwrap().person,
    );
    mum.send(GroupCommand::Create {
        name: "Work".into(),
        your_name: "Manager".into(),
        computer_name: "Office".into(),
    });
    let work = mum.roster(|r| r.name == "Work").await;
    let mut copy = ProjectPublication {
        audience: stale,
        id: "project-one".into(),
        title: "Kitchen".into(),
        text: Some("# Private plan".into()),
        space: pair,
        previous: None,
    };
    assert!(
        !publish(&mum, &copy).await,
        "changed membership requires review"
    );
    copy.audience = ProjectAudience::of(&roster, &sam.device).unwrap();
    assert!(!publish(&sam, &copy).await, "a viewer cannot publish");
    copy.audience = audience;
    assert!(publish(&mum, &copy).await);
    let first = dad
        .wait(|event| match event {
            GroupEvent::ProjectGroups(groups) => groups
                .iter()
                .find(|g| g.audience.id == roster.group)?
                .projects
                .iter()
                .find(|item| item.language == SHARED_PROJECT && item.is_latest())
                .cloned(),
            _ => None,
        })
        .await;
    assert_eq!(first.space, pair);
    assert_eq!(&*first.content, "# Private plan");
    assert!(
        !publish(&mum, &copy).await,
        "a retry cannot duplicate the same share"
    );
    copy.previous = Some(first.id);
    copy.text = Some("# Revised plan".into());
    copy.space = Space::Group;
    assert!(
        !publish(&mum, &copy).await,
        "a private revision cannot become public"
    );
    copy.space = pair;
    assert!(publish(&mum, &copy).await);
    let latest = dad
        .artifacts(|items| {
            items
                .iter()
                .any(|a| a.is_latest() && a.replaces.contains(&first.id))
        })
        .await;
    let latest = latest.iter().find(|a| a.is_latest()).unwrap();
    assert_eq!(latest.space, pair);
    assert_eq!(&*latest.content, "# Revised plan");
    copy.text = None;
    assert!(
        !publish(&mum, &copy).await,
        "must stop the reviewed version"
    );
    copy.previous = Some(latest.id);
    assert!(publish(&mum, &copy).await);
    dad.artifacts(|items| items.iter().any(|a| a.id == latest.id && !a.is_latest()))
        .await;
    mum.send(GroupCommand::Load);
    assert_eq!(mum.roster(|_| true).await.group, work.group);
    assert_eq!(mum.artifacts(|_| true).await.len(), 0);
    sam.send(GroupCommand::Load);
    assert_eq!(sam.artifacts(|_| true).await.len(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn silent_discovery_reports_the_invite_link_and_the_same_session_can_join() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 61).await;
    let dad = Computer::start(&net, 62);
    mum.send(dad_invite());
    let code = mum.short_code().await;
    // Model a network that accepted the announcement but delivered nothing.
    net.pairing.lock().expect("not poisoned").clear();
    dad.send(GroupCommand::JoinWithCode {
        code,
        computer_name: "Desktop".into(),
    });
    dad.wait(|event| match event {
        GroupEvent::Pairing(sovra_core::group::PairingStep::Failed(
            sovra_core::group::PairingFailure::Unreachable,
        )) => Some(()),
        _ => None,
    })
    .await;
    let message = dad
        .wait(|event| match event {
            GroupEvent::Problem(problem) => Some(problem.message().to_string()),
            _ => None,
        })
        .await;
    assert!(message.contains("Invite link"), "{message}");
    mum.send(invite("Dad"));
    dad.send(GroupCommand::Join {
        link: mum.link().await,
        computer_name: "Desktop".into(),
    });
    dad.roster(|state| state.admits(&dad.device)).await;
    mum.roster(|state| state.admits(&dad.device)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_discovery_offers_an_explicit_link_instead_of_a_useless_code() {
    let net = Arc::new(Network {
        no_discovery: true,
        ..Network::default()
    });
    let mum = founded(&net, 61).await;
    mum.send(dad_invite());
    let message = mum
        .wait(|event| match event {
            GroupEvent::Problem(problem) => Some(problem.message().to_owned()),
            GroupEvent::ShortCodeReady { .. } | GroupEvent::InviteReady { .. } => {
                panic!("neither a code nor an unsolicited link should be issued")
            }
            _ => None,
        })
        .await;
    assert!(message.contains("Create invite link"), "{message}");
    assert_eq!(*net.pairing.lock().expect("not poisoned"), BTreeMap::new());
    mum.send(invite("Dad"));
    assert!(mum.link().await.starts_with("sovra://join/"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn circle_addition_and_role_promotion_grant_historical_keys() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 161).await;
    mum.send(invite_as("Sam", Role::Contributor));
    let sam = joined(&net, 162, mum.link().await, 2).await;
    let roster = mum.roster(|r| r.admits(&sam.device)).await;
    let sam_person = roster.owner_of(&sam.device).unwrap().person;
    let mum_person = roster.owner_of(&mum.device).unwrap().person;

    // Mum shares a note before promoting Sam from Contributor to Member.
    mum.send(GroupCommand::Share {
        text: "Earlier family note".into(),
        about: Vec::new(),
        with: None,
    });
    mum.knowledge(|details| has(details, "Earlier family note"))
        .await;

    // Promote Sam -> Member: Mum issues historical KeyGrants so Sam reads it.
    mum.send(GroupCommand::ChangeRole {
        person: sam_person,
        role: Role::Member,
    });
    sam.knowledge(|details| has(details, "Earlier family note"))
        .await;

    // Create a circle without Sam, share inside it, then add Sam.
    let slug = sovra_core::swarm::department::DepartmentId::new("legal").expect("slug");
    mum.send(GroupCommand::SetDepartment {
        slug: slug.clone(),
        name: "Legal".into(),
        members: [mum_person].into_iter().collect(),
    });
    let dept_id = mum
        .roster(|r| r.departments.values().any(|d| d.slug == slug))
        .await
        .departments
        .iter()
        .find(|(_, d)| d.slug == slug)
        .map(|(id, _)| *id)
        .expect("dept id");
    mum.send(GroupCommand::ShareInDepartment {
        department: dept_id,
        text: "Historical circle note".into(),
        about: Vec::new(),
    });
    mum.knowledge(|details| has(details, "Historical circle note"))
        .await;
    mum.send(GroupCommand::SetDepartment {
        slug,
        name: "Legal".into(),
        members: [mum_person, sam_person].into_iter().collect(),
    });
    sam.knowledge(|details| has(details, "Historical circle note"))
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn contributor_note_reaches_admin_across_sync() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 165).await;
    mum.send(invite_as("Sam", Role::Contributor));
    let sam = joined(&net, 166, mum.link().await, 2).await;
    mum.roster(|r| r.admits(&sam.device)).await;

    sam.send(GroupCommand::Share {
        text: "Field report from contributor".into(),
        about: Vec::new(),
        with: None,
    });
    mum.send(GroupCommand::CheckNow);
    mum.knowledge(|details| has(details, "Field report from contributor"))
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shared_file_transfers_chunks_and_erase_removes_it() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 168).await;
    mum.send(invite("Dad"));
    let dad = joined(&net, 169, mum.link().await, 2).await;
    mum.roster(|r| r.admits(&dad.device)).await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("notes.bin");
    let payload: Vec<u8> = (0u32..(300 * 1024))
        .map(|i| u8::try_from(i % 251).expect("fits in u8"))
        .collect();
    std::fs::write(&src, &payload).expect("write");

    mum.send(GroupCommand::ShareFile {
        path: src.to_string_lossy().into_owned(),
        file_name: "notes.bin".into(),
        mime_type: "application/octet-stream".into(),
        caption: "Binary backup".into(),
        space: sovra_core::group::Space::Group,
        request_id: Some(sovra_core::group::ShareRequestId(77)),
    });
    mum.wait(|event| match event {
        GroupEvent::Shared {
            request_id: Some(sovra_core::group::ShareRequestId(77)),
            ..
        } => Some(()),
        _ => None,
    })
    .await;
    let file_id = dad
        .wait(|event| match event {
            GroupEvent::Files(files) if !files.is_empty() => Some(files[0].id),
            _ => None,
        })
        .await;
    let out = tmp.path().join("saved-notes.bin");
    dad.send(GroupCommand::SaveFileLocally {
        id: file_id,
        target_path: Some(out.to_string_lossy().into_owned()),
    });
    dad.wait(|event| match event {
        GroupEvent::FileProgress { id, percent: 100 } if id == file_id => Some(()),
        _ => None,
    })
    .await;
    assert_eq!(std::fs::read(&out).expect("read saved"), payload);

    mum.send(GroupCommand::Erase { detail: file_id });
    dad.wait(|event| match event {
        GroupEvent::Files(files)
            if files
                .iter()
                .any(|f| f.id == file_id && matches!(f.status, DetailStatus::Redacted)) =>
        {
            Some(())
        }
        _ => None,
    })
    .await;
}

/// Shares `contents` as a file called `name` and returns its id.
async fn share_file(
    computer: &Computer,
    request: u64,
    name: &str,
    contents: &[u8],
) -> sovra_core::group::OpHash {
    let tmp = tempfile::tempdir().expect("tempdir");
    let source = tmp.path().join("source");
    std::fs::write(&source, contents).expect("write");
    let request_id = sovra_core::group::ShareRequestId(request);
    computer.send(GroupCommand::ShareFile {
        path: source.to_string_lossy().into_owned(),
        file_name: name.into(),
        mime_type: "application/octet-stream".into(),
        // Marks which of two files with one name this is.
        caption: format!("file {request}"),
        space: sovra_core::group::Space::Group,
        request_id: Some(request_id),
    });
    computer
        .wait(|event| match event {
            GroupEvent::Files(files) => files
                .iter()
                .find(|file| file.caption == format!("file {request}"))
                .map(|file| file.id),
            _ => None,
        })
        .await
}

/// Waits until `count` shared files are saved, and returns where each one went.
async fn saved_files(computer: &Computer, count: usize) -> Vec<sovra_core::group::SavedFile> {
    let mut all = Vec::new();
    while all.len() < count {
        all.push(
            computer
                .wait(|event| match event {
                    GroupEvent::FileSaved { saved, .. } => Some(saved),
                    GroupEvent::Problem(problem) => panic!("{}", problem.message()),
                    _ => None,
                })
                .await,
        );
    }
    all
}

/// Every file in a folder with its contents, by name.
fn files_in(folder: &std::path::Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(folder)
        .expect("folder")
        .map(|entry| {
            let entry = entry.expect("entry");
            (
                entry.file_name().into_string().expect("plain name"),
                std::fs::read(entry.path()).expect("read"),
            )
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn saving_a_shared_file_never_replaces_one_that_is_already_there() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 173).await;
    let shared = share_file(&mum, 1, "Quote.pdf", b"the quote from the group").await;
    let downloads = mum.downloads.path().to_path_buf();
    std::fs::write(downloads.join("Quote.pdf"), b"my own quote").expect("write");

    let save = || {
        mum.send(GroupCommand::SaveFileLocally {
            id: shared,
            target_path: None,
        });
    };
    save();
    let first = saved_files(&mum, 1).await.remove(0);
    assert_eq!(first.file_name, "Quote (2).pdf");
    assert_eq!(first.taken.as_deref(), Some("Quote.pdf"));
    save();
    assert_eq!(saved_files(&mum, 1).await[0].file_name, "Quote (3).pdf");

    let expected: BTreeMap<String, Vec<u8>> = [
        ("Quote.pdf", b"my own quote".to_vec()),
        ("Quote (2).pdf", b"the quote from the group".to_vec()),
        ("Quote (3).pdf", b"the quote from the group".to_vec()),
    ]
    .into_iter()
    .map(|(name, contents)| (name.to_owned(), contents))
    .collect();
    assert_eq!(files_in(&downloads), expected, "and no temporary file");

    // The exact place picked in the system's save dialog, which asked first, is used.
    let picked = downloads.join("Quote.pdf");
    mum.send(GroupCommand::SaveFileLocally {
        id: shared,
        target_path: Some(picked.to_string_lossy().into_owned()),
    });
    let saved = saved_files(&mum, 1).await.remove(0);
    assert_eq!((saved.file_name.as_str(), saved.taken), ("Quote.pdf", None));
    assert_eq!(
        std::fs::read(&picked).expect("read"),
        b"the quote from the group"
    );
}

/// Two different files with one name are saved over and over at the same time, while
/// another program keeps creating files with the very names Sovra is about to use.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn saves_of_one_name_at_the_same_time_keep_every_file_whole() {
    const EACH: usize = 12;
    let net = Arc::new(Network::default());
    let mum = founded(&net, 174).await;
    let (one, two) = (vec![1u8; 300 * 1024], vec![2u8; 300 * 1024]);
    let first = share_file(&mum, 1, "backup.tar.gz", &one).await;
    let second = share_file(&mum, 2, "backup.tar.gz", &two).await;
    let downloads = mum.downloads.path().to_path_buf();

    let busy = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let other_program = {
        let (busy, downloads) = (busy.clone(), downloads.clone());
        std::thread::spawn(move || {
            let mut made = 0usize;
            while busy.load(std::sync::atomic::Ordering::SeqCst) {
                for copy in 1..=200 {
                    let name = sovra_core::group::numbered_file_name("backup.tar.gz", copy);
                    if let Ok(mut file) = std::fs::File::create_new(downloads.join(name)) {
                        std::io::Write::write_all(&mut file, b"made by another program")
                            .expect("write");
                        made += 1;
                        break;
                    }
                }
                std::thread::yield_now();
                if made == 60 {
                    break;
                }
            }
            made
        })
    };
    for _ in 0..EACH {
        for id in [first, second] {
            mum.send(GroupCommand::SaveFileLocally {
                id,
                target_path: None,
            });
        }
    }
    let saved = saved_files(&mum, EACH * 2).await;
    busy.store(false, std::sync::atomic::Ordering::SeqCst);
    let made = other_program.join().expect("other program");

    let names: BTreeSet<_> = saved.iter().map(|saved| saved.file_name.clone()).collect();
    assert_eq!(names.len(), EACH * 2, "each save has a name of its own");
    let files = files_in(&downloads);
    let holding = |contents: &[u8]| files.values().filter(|held| *held == contents).count();
    assert_eq!(holding(&one), EACH);
    assert_eq!(holding(&two), EACH);
    assert_eq!(holding(b"made by another program"), made);
    assert_eq!(
        files.len(),
        EACH * 2 + made,
        "nothing else, half written or temporary"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_group_audit_does_not_fork_across_two_groups() {
    let net = Arc::new(Network::default());
    let mum = founded(&net, 171).await;
    mum.send(GroupCommand::Share {
        text: "Family note".into(),
        about: Vec::new(),
        with: None,
    });
    mum.knowledge(|d| has(d, "Family note")).await;
    mum.send(GroupCommand::Create {
        name: "Work".into(),
        your_name: "Alice".into(),
        computer_name: "Laptop".into(),
    });
    let work = mum.roster(|r| r.name == "Work").await;
    mum.send(in_group(
        work.group,
        GroupCommand::Share {
            text: "Work note".into(),
            about: Vec::new(),
            with: None,
        },
    ));
    mum.knowledge(|d| has(d, "Work note")).await;
    let summary = mum
        .wait(|event| match event {
            GroupEvent::Audit(summary) if summary.checked => Some(summary),
            _ => None,
        })
        .await;
    assert!(
        summary.forked.is_empty(),
        "audit forked: {:?}",
        summary.forked
    );
    assert_eq!(work.name, "Work");
}
