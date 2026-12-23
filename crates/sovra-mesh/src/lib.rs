//! Peer-to-peer adapter for groups: the only crate that names `iroh`.
//!
//! Owns this computer's device key (an Ed25519 secret that never leaves the
//! adapter), dials other computers by their public key over QUIC with hole punching
//! and an encrypted relay fallback, and carries [`PeerRequest`]s one per stream.
//! One connection per computer stays open and is reused: across the internet the
//! first packets travel through a relay while a direct way is found, so a fresh
//! connection per message would keep every message on the slow road.
//! It decides nothing: every rule (who may join, sync or push, how history folds)
//! lives in `sovra_core::group`, and every task runs on the spawner the runtime
//! hands in, so the runtime owns cancellation. This crate never names `tokio`.

mod cipher;
mod remote;
mod store;
mod swarm;

use std::str::FromStr as _;
use std::sync::Arc;

use iroh::endpoint::presets;
use iroh::{Endpoint, EndpointAddr, PublicKey, RelayUrl, SecretKey, TransportAddr};
use sovra_core::group::{
    DeviceId, GroupTransport, MAX_PEER_MESSAGE_BYTES, PEER_ALPN, PEER_ALPN_DEFLATE, PeerAddress,
    PeerHandler, PeerRequest, PeerResponse, Reachability, Route, RunBlocking, Signature,
    SignatureVerifier, Spawn, TransportError,
};

pub use remote::RemoteMesh;
pub use store::{FileGroupStore, FileGroupStores};
pub use swarm::{OsRandom, SwarmKeys};

/// How far this computer reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Direct connections only: the same network, or tests. No relays, no lookups.
    LocalOnly,
    /// Relays and key-based address lookup, so computers find each other through
    /// home routers. Development uses n0's public relays (not for production; see
    /// roadmap decision D4).
    Internet,
    /// Like [`Self::Internet`], but never a direct connection: every packet goes
    /// through a relay, as on a network that blocks everything else. For checking
    /// that a group still works on such a network; slower, so not for daily use.
    RelayOnly,
}

/// How long a computer may take to get onto the internet after starting before
/// it is called offline instead of "getting connected".
const CONNECTING_GRACE: std::time::Duration = std::time::Duration::from_secs(20);

/// The handler and task spawner [`GroupTransport::serve`] was started with.
#[derive(Clone, Default)]
struct Serving(Arc<std::sync::Mutex<Option<Server>>>);

/// Who answers requests, and where their tasks run.
type Server = (Arc<dyn PeerHandler>, Spawn);

impl std::fmt::Debug for Serving {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Serving")
    }
}

impl Serving {
    fn get(&self) -> Option<Server> {
        self.0
            .lock()
            .expect("serving lock is never poisoned")
            .clone()
    }

    fn set(&self, serving: Option<Server>) {
        *self.0.lock().expect("serving lock is never poisoned") = serving;
    }
}

/// One open connection per computer, reused for every request to it.
type Pool = Arc<std::sync::Mutex<std::collections::BTreeMap<DeviceId, Pooled>>>;

/// A connection younger than this that is replaced in the pool is left to finish
/// what it carries: two computers that dial each other at the same moment each
/// end up using the other's connection, and neither is cut off.
const SETTLED_AFTER: std::time::Duration = std::time::Duration::from_secs(2);

/// Makes the connection `from` just opened the one this computer uses for its
/// own requests to `from`. Requests travel both ways on one connection, so there
/// is nothing to dial; and when a computer comes back after a crash, a closed
/// lid or a quick restart, with no goodbye, its first word arrives on a new
/// connection and the answer goes straight back on it. Dialling it instead can
/// hang for half a minute, because the connections it left behind go on looking
/// open and packets keep going to where it used to be.
///
/// The connection it replaces, if it has been in use for a while, is closed:
/// whatever was waiting on it was waiting for a program that is gone, and is
/// sent again on the new one.
///
/// Returns the count of requests travelling on the connection, for the task that
/// answers the other computer's requests on it to share.
fn adopt(
    pool: &Pool,
    from: DeviceId,
    connection: &iroh::endpoint::Connection,
) -> Arc<std::sync::atomic::AtomicUsize> {
    let busy = Arc::<std::sync::atomic::AtomicUsize>::default();
    let replaced = pool
        .lock()
        .expect("connection pool lock is never poisoned")
        .insert(
            from,
            Pooled {
                connection: connection.clone(),
                busy: busy.clone(),
                opened: std::time::Instant::now(),
            },
        );
    if let Some(replaced) = replaced
        && replaced.connection.stable_id() != connection.stable_id()
        && replaced.opened.elapsed() >= SETTLED_AFTER
    {
        replaced.connection.close(0u32.into(), b"replaced");
    }
    busy
}

/// Forgets `connection` once it has closed, unless the pool has moved on to
/// another one for `device` since. Without this a computer that only ever
/// called in, then went away, would stay in the pool for good.
fn forget(pool: &Pool, device: &DeviceId, connection: &iroh::endpoint::Connection) {
    let mut pool = pool.lock().expect("connection pool lock is never poisoned");
    if pool
        .get(device)
        .is_some_and(|pooled| pooled.connection.stable_id() == connection.stable_id())
    {
        pool.remove(device);
    }
}

/// A pooled connection and how many requests are travelling on it right now, in
/// either direction: this computer's own, and the other computer's that are
/// being read or answered here.
#[derive(Debug, Clone)]
struct Pooled {
    connection: iroh::endpoint::Connection,
    busy: Arc<std::sync::atomic::AtomicUsize>,
    opened: std::time::Instant,
}

/// Counts one of the other computer's requests on a connection from the moment
/// its stream is accepted until it is answered, so this computer giving up on a
/// request of its own never closes a connection the other one is still using.
struct Travelling(Arc<std::sync::atomic::AtomicUsize>);

impl Travelling {
    fn start(busy: &Arc<std::sync::atomic::AtomicUsize>) -> Self {
        busy.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self(busy.clone())
    }
}

impl Drop for Travelling {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// The most requests another computer may have open on one connection at once.
/// Further ones wait their turn; they are not refused.
const MAX_STREAMS_PER_CONNECTION: u32 = 16;

/// How much any computer that connects may make this one hold, checked before
/// anything is known about who is asking: the device key is in every invitation
/// and announced on the local network, so strangers can connect too.
#[derive(Debug, Clone, Copy)]
struct Limits {
    /// How long a request may take to arrive, whatever its size.
    read_base: std::time::Duration,
    /// Extra time allowed for each mebibyte that has arrived, so a large
    /// document on a slow relay (tens of kilobytes a second) still gets through
    /// while a stream that sends nothing, or a trickle, is dropped.
    read_per_mib: std::time::Duration,
    /// Connections other computers may have open to this one at once.
    max_incoming: usize,
    /// Bytes of requests that may be held, still arriving or being unpacked,
    /// across every connection at once.
    max_reading_bytes: usize,
    /// The largest request taken from a computer the handler does not know
    /// (see [`PeerHandler::knows`]), on the wire and unpacked. Such a computer
    /// can only ask to join, which is a few kilobytes; its requests are also
    /// read one at a time.
    max_unknown_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            read_base: std::time::Duration::from_secs(60),
            read_per_mib: std::time::Duration::from_secs(60),
            max_incoming: 256,
            max_reading_bytes: 16 * MAX_PEER_MESSAGE_BYTES,
            max_unknown_bytes: 64 * 1024,
        }
    }
}

/// What other computers are making this one hold right now, against [`Limits`].
#[derive(Debug, Default)]
struct Intake {
    limits: Limits,
    incoming: std::sync::atomic::AtomicUsize,
    reading: std::sync::atomic::AtomicUsize,
    /// Where large messages are packed and unpacked, once the runtime says.
    offload: Offload,
}

/// A message this large (as JSON) is packed, or unpacked and read, through the
/// runtime's [`RunBlocking`]: deflating megabytes takes a noticeable fraction of
/// a second, and other group traffic must not wait behind it on an async thread.
const HEAVY_FRAME_BYTES: usize = 256 * 1024;
/// The same for a deflated message as it arrives, which is a few times smaller
/// than what it unpacks to.
const HEAVY_PACKED_BYTES: usize = HEAVY_FRAME_BYTES / 4;

/// Somewhere to do heavy computing off the async threads, given by the runtime
/// (this crate starts no threads of its own). Until it is given, work is done
/// where it arises.
#[derive(Default)]
struct Offload(std::sync::OnceLock<RunBlocking>);

impl std::fmt::Debug for Offload {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("Offload")
            .field(&self.0.get().is_some())
            .finish()
    }
}

impl Offload {
    /// Runs `work` and gives back what it made. `None` only when it was started
    /// elsewhere and did not finish (it panicked there).
    async fn run<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let Some(run) = self.0.get() else {
            return Some(work());
        };
        let job = Arc::new(std::sync::Mutex::new(Some(work)));
        let made = Arc::new(std::sync::Mutex::new(None));
        let (taken, out) = (job.clone(), made.clone());
        run(Box::new(move || {
            // Taken out before it runs, so neither lock is held while it does.
            let work = taken.lock().expect("job lock is never poisoned").take();
            if let Some(work) = work {
                let value = work();
                *out.lock().expect("result lock is never poisoned") = Some(value);
            }
        }))
        .await;
        if let Some(value) = made.lock().expect("result lock is never poisoned").take() {
            return Some(value);
        }
        // Never started (the runtime is shutting down): do it here after all.
        let work = job.lock().expect("job lock is never poisoned").take()?;
        Some(work())
    }
}

impl Intake {
    /// Counts one more incoming connection, or `None` when there are too many.
    fn admit(self: &Arc<Self>) -> Option<Admitted> {
        use std::sync::atomic::Ordering::SeqCst;
        let max = self.limits.max_incoming;
        self.incoming
            .try_update(SeqCst, SeqCst, |open| (open < max).then_some(open + 1))
            .ok()
            .map(|_| Admitted(self.clone()))
    }

    /// Sets `bytes` more aside for a request that is arriving. `false` when
    /// that would go over what all requests together may hold.
    fn reserve(&self, held: &mut Reading, bytes: usize) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        let max = self.limits.max_reading_bytes;
        let reserved = self
            .reading
            .try_update(SeqCst, SeqCst, |reading| {
                reading.checked_add(bytes).filter(|total| *total <= max)
            })
            .is_ok();
        if reserved {
            held.bytes = held.bytes.saturating_add(bytes);
        }
        reserved
    }
}

/// One incoming connection, counted until it ends.
struct Admitted(Arc<Intake>);

impl Drop for Admitted {
    fn drop(&mut self) {
        self.0
            .incoming
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// The bytes one arriving request holds, given back when it has been unpacked
/// (or dropped).
struct Reading {
    intake: Arc<Intake>,
    bytes: usize,
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.intake
            .reading
            .fetch_sub(self.bytes, std::sync::atomic::Ordering::SeqCst);
    }
}

/// One dial to a computer in progress, and whoever is waiting for it to end.
#[derive(Debug, Default)]
struct Dial {
    waiting: Vec<std::task::Waker>,
    /// Whether the dial is over, however it went.
    ended: bool,
    /// Why it failed, if it did.
    failed: Option<TransportError>,
}

/// The dials in progress, one per computer: several requests to a computer
/// with no connection yet (as at startup) share one dial instead of each
/// opening a connection of its own that then stays open.
type Dials =
    Arc<std::sync::Mutex<std::collections::BTreeMap<DeviceId, Arc<std::sync::Mutex<Dial>>>>>;

/// Holds the right to dial one computer. Dropping it (the dial ended, or the
/// runtime stopped waiting) wakes everyone waiting on it.
struct Dialling {
    dials: Dials,
    device: DeviceId,
    dial: Arc<std::sync::Mutex<Dial>>,
    failed: Option<TransportError>,
}

impl Drop for Dialling {
    fn drop(&mut self) {
        let mut dials = self
            .dials
            .lock()
            .expect("dial table lock is never poisoned");
        if dials
            .get(&self.device)
            .is_some_and(|dial| Arc::ptr_eq(dial, &self.dial))
        {
            dials.remove(&self.device);
        }
        drop(dials);
        let mut dial = self.dial.lock().expect("dial lock is never poisoned");
        dial.ended = true;
        dial.failed = self.failed.take();
        for waker in dial.waiting.drain(..) {
            waker.wake();
        }
    }
}

/// Counts one of this computer's requests on a pooled connection. When the
/// request ends without an answer (it failed, or the runtime stopped waiting and
/// dropped it) and nothing else is travelling on the connection in either
/// direction, the connection is closed and forgotten: a computer that restarted
/// is then dialled afresh at once, not after its old connection times out. While
/// anything else is on the connection it is left alone, so a large document is
/// never cut off by a small question beside it running out of time, whichever
/// of the two computers is sending the document.
struct InFlight<'a> {
    pool: &'a Pool,
    device: DeviceId,
    pooled: Pooled,
    answered: bool,
}

impl<'a> InFlight<'a> {
    fn start(pool: &'a Pool, device: DeviceId, pooled: Pooled) -> Self {
        pooled
            .busy
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self {
            pool,
            device,
            pooled,
            answered: false,
        }
    }
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        let left = self
            .pooled
            .busy
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst)
            .saturating_sub(1);
        if self.answered || left > 0 {
            return;
        }
        let mut pool = self
            .pool
            .lock()
            .expect("connection pool lock is never poisoned");
        if pool.get(&self.device).is_some_and(|pooled| {
            pooled.connection.stable_id() == self.pooled.connection.stable_id()
        }) {
            pool.remove(&self.device);
        }
        drop(pool);
        self.pooled.connection.close(0u32.into(), b"gave up");
    }
}

/// Why the mesh could not start.
#[derive(Debug, thiserror::Error)]
pub enum MeshError {
    #[error("couldn't open the network connection: {0}")]
    Bind(String),
}

/// Ed25519 checks for group operations, using the same keys the transport dials.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ed25519Verifier;

impl SignatureVerifier for Ed25519Verifier {
    fn verify(&self, signer: &DeviceId, message: &[u8], signature: &Signature) -> bool {
        PublicKey::from_bytes(signer.as_bytes()).is_ok_and(|key| {
            key.verify(message, &iroh::Signature::from_bytes(&signature.0))
                .is_ok()
        })
    }
}

/// This computer's place in the peer-to-peer network.
#[derive(Debug, Clone)]
pub struct Mesh {
    endpoint: Endpoint,
    secret: SecretKey,
    cipher: Arc<cipher::MeshCipher>,
    /// Optional multicast lookup. Successful setup does not guarantee delivery.
    /// Explicit invite addresses and the authenticated endpoint are independent.
    nearby: Option<iroh_mdns_address_lookup::MdnsAddressLookup>,
    /// Computers heard on this network and the tag each announces, kept up to date
    /// from the moment the group service starts. Discovery only reports new or
    /// changed computers, so a code shown before someone presses Join is still here.
    heard: Arc<std::sync::Mutex<std::collections::BTreeMap<DeviceId, Heard>>>,
    /// Broadcast trees (iroh-gossip) on this same endpoint, for audit checkpoints.
    gossip: iroh_gossip::Gossip,
    /// Addresses the group already knows, so gossip can dial members by key alone.
    known: iroh::address_lookup::memory::MemoryLookup,
    /// Joined topics and their senders.
    topics: Topics,
    /// Open connections to other computers, reused request after request.
    pool: Pool,
    /// Dials in progress, so requests to one computer share a dial.
    dials: Dials,
    /// What other computers may make this one hold, and what they hold now.
    intake: Arc<Intake>,
    /// Who answers requests, once [`GroupTransport::serve`] has started: a
    /// connection this computer opens carries the other computer's requests too.
    serving: Serving,
    reach: Reach,
    started: std::time::Instant,
    /// The relays this endpoint uses now: the standard ones, or the one its
    /// person chose. Swapped in place by [`GroupTransport::use_relay`].
    relays: Arc<std::sync::Mutex<Vec<RelayUrl>>>,
}

/// Joined broadcast topics.
type Topics = Arc<std::sync::Mutex<std::collections::BTreeMap<[u8; 32], Topic>>>;

/// One broadcast topic this computer has joined, or is joining.
#[derive(Debug)]
struct Topic {
    /// Which join this is, so a listener that ended forgets only its own.
    join: u64,
    /// `None` while the join is still under way.
    sender: Option<iroh_gossip::GossipSender>,
}

/// Forgets one join of a topic when dropped: the join failed or was abandoned,
/// or its listener ended. The next join then subscribes afresh instead of
/// finding a topic nobody listens to.
struct Joining {
    topics: Topics,
    topic: [u8; 32],
    join: u64,
}

impl Drop for Joining {
    fn drop(&mut self) {
        let mut topics = self
            .topics
            .lock()
            .expect("topic table lock is never poisoned");
        if topics
            .get(&self.topic)
            .is_some_and(|joined| joined.join == self.join)
        {
            topics.remove(&self.topic);
        }
    }
}

/// One computer heard on this network.
#[derive(Debug, Clone)]
struct Heard {
    seen: std::time::Instant,
    address: PeerAddress,
    tag: Option<String>,
}

impl Heard {
    fn matches(&self, wanted: &str, now: std::time::Instant) -> bool {
        // The discovery library may stop receiving after an interface goes
        // away without closing its subscription or emitting expiry events.
        let lifetime = std::time::Duration::from_millis(
            sovra_core::group::SHORT_CODE_LIFETIME_MS.unsigned_abs(),
        );
        now.saturating_duration_since(self.seen) < lifetime && self.tag.as_deref() == Some(wanted)
    }
}

/// The mDNS service Sovra computers announce under (not iroh's shared default).
const NEARBY_SERVICE: &str = "sovra";
/// The tag a computer announces while it shows a same-room code, before its hint.
const PAIRING_TAG: &str = "sovra-pair-";

impl Mesh {
    /// Binds the endpoint. Must run inside the runtime's async reactor.
    pub async fn bind(device_secret: [u8; 32], reach: Reach) -> Result<Self, MeshError> {
        Self::bind_with_relay(device_secret, reach, None).await
    }

    /// Like [`Self::bind`], on the relay this computer's person chose instead of
    /// the standard ones (`None`). A same-network computer uses no relay at all.
    pub async fn bind_with_relay(
        device_secret: [u8; 32],
        reach: Reach,
        relay: Option<&str>,
    ) -> Result<Self, MeshError> {
        Self::bind_discovering(device_secret, reach, relay, |id| {
            iroh_mdns_address_lookup::MdnsAddressLookup::builder()
                .service_name(NEARBY_SERVICE)
                .build(id)
        })
        .await
    }

    async fn bind_discovering<E: std::fmt::Display>(
        device_secret: [u8; 32],
        reach: Reach,
        relay: Option<&str>,
        discover: impl FnOnce(PublicKey) -> Result<iroh_mdns_address_lookup::MdnsAddressLookup, E>,
    ) -> Result<Self, MeshError> {
        let secret = SecretKey::from_bytes(&device_secret);
        let chosen = relay.map(RelayUrl::from_str).transpose().map_err(|error| {
            MeshError::Bind(format!("that relay address can't be used: {error}"))
        })?;
        let relays: Vec<RelayUrl> = match (reach, &chosen) {
            (Reach::LocalOnly, _) => Vec::new(),
            (Reach::Internet | Reach::RelayOnly, Some(chosen)) => vec![chosen.clone()],
            (Reach::Internet | Reach::RelayOnly, None) => {
                iroh::RelayMode::Default.relay_map().urls()
            }
        };
        let builder = match reach {
            Reach::LocalOnly => Endpoint::builder(presets::Minimal),
            Reach::Internet => Endpoint::builder(presets::N0),
            Reach::RelayOnly => Endpoint::builder(presets::N0).clear_ip_transports(),
        };
        let builder = match (reach, chosen) {
            (Reach::Internet | Reach::RelayOnly, Some(chosen)) => {
                builder.relay_mode(iroh::RelayMode::Custom(iroh::RelayMap::from_iter([chosen])))
            }
            _ => builder,
        };
        let endpoint = builder
            .secret_key(secret.clone())
            .alpns(vec![
                // The accepting side chooses: deflated frames when the caller
                // knows them, plain ones for a computer on an older Sovra.
                PEER_ALPN_DEFLATE.to_vec(),
                PEER_ALPN.to_vec(),
                iroh_gossip::ALPN.to_vec(),
            ])
            // One-way streams keep their default: broadcasts (iroh-gossip)
            // travel on them over this same endpoint.
            .transport_config(
                iroh::endpoint::QuicTransportConfig::builder()
                    .max_concurrent_bidi_streams(MAX_STREAMS_PER_CONNECTION.into())
                    .build(),
            )
            .bind()
            .await
            .map_err(|error| MeshError::Bind(error.to_string()))?;
        let gossip = iroh_gossip::Gossip::builder().spawn(endpoint.clone());
        let known = iroh::address_lookup::memory::MemoryLookup::new();
        tracing::info!(device = %endpoint.id().fmt_short(), ?reach, "group network ready");
        let cipher = Arc::new(cipher::MeshCipher::new(&device_secret));
        // Multicast setup is best effort. A relay-only endpoint must never
        // advertise locally. Send failures after setup look like a silent LAN.
        let nearby = if reach == Reach::RelayOnly {
            None
        } else {
            discover(endpoint.id())
                .inspect_err(|error| tracing::info!(%error, "nearby discovery unavailable"))
                .ok()
        };
        if let Ok(lookup) = endpoint.address_lookup() {
            if let Some(nearby) = &nearby {
                lookup.add(nearby.clone());
            }
            lookup.add(known.clone());
        }
        Ok(Self {
            endpoint,
            secret,
            cipher,
            nearby,
            heard: Arc::default(),
            gossip,
            known,
            topics: Arc::default(),
            pool: Arc::default(),
            dials: Arc::default(),
            intake: Arc::default(),
            serving: Serving::default(),
            reach,
            started: std::time::Instant::now(),
            relays: Arc::new(std::sync::Mutex::new(relays)),
        })
    }

    /// The pooled connection to `device`, if it is still open.
    fn open_connection(&self, device: &DeviceId) -> Option<Pooled> {
        self.pool
            .lock()
            .expect("connection pool lock is never poisoned")
            .get(device)
            .filter(|pooled| pooled.connection.close_reason().is_none())
            .cloned()
    }

    /// The right to dial `device`, or the connection (or failure) of the dial
    /// that was already under way when this one asked.
    async fn dial_turn(
        &self,
        device: DeviceId,
    ) -> Result<Result<Pooled, Dialling>, TransportError> {
        loop {
            if let Some(pooled) = self.open_connection(&device) {
                return Ok(Ok(pooled));
            }
            let under_way = {
                let mut dials = self
                    .dials
                    .lock()
                    .expect("dial table lock is never poisoned");
                if let Some(dial) = dials.get(&device) {
                    Ok(dial.clone())
                } else {
                    let dial = Arc::<std::sync::Mutex<Dial>>::default();
                    dials.insert(device, dial.clone());
                    Err(dial)
                }
            };
            let dial = match under_way {
                Ok(dial) => dial,
                Err(dial) => {
                    return Ok(Err(Dialling {
                        dials: self.dials.clone(),
                        device,
                        dial,
                        failed: None,
                    }));
                }
            };
            let failed = std::future::poll_fn(|cx| {
                let mut dial = dial.lock().expect("dial lock is never poisoned");
                if dial.ended {
                    std::task::Poll::Ready(dial.failed.clone())
                } else {
                    dial.waiting.push(cx.waker().clone());
                    std::task::Poll::Pending
                }
            })
            .await;
            // The computer that could not be reached a moment ago is not dialled
            // again by everyone who was waiting, one after another.
            if let Some(error) = failed {
                return Err(error);
            }
        }
    }

    /// The open connection to `to`, or a new one. A pooled connection that has
    /// closed since (the other computer went away) is replaced. Requests that
    /// find no connection at the same moment share one dial.
    async fn connection(&self, to: &PeerAddress) -> Result<Pooled, TransportError> {
        let mut dialling = match self.dial_turn(to.device).await? {
            Ok(pooled) => return Ok(pooled),
            Err(dialling) => dialling,
        };
        let dialled = async {
            self.endpoint
                .connect_with_opts(
                    Self::target(to)?,
                    PEER_ALPN_DEFLATE,
                    iroh::endpoint::ConnectOptions::new()
                        .with_additional_alpns(vec![PEER_ALPN.to_vec()]),
                )
                .await
                .map_err(|error| TransportError::Unreachable(error.to_string()))?
                .await
                .map_err(|error| TransportError::Unreachable(error.to_string()))
        }
        .await;
        let connection = match dialled {
            Ok(connection) => connection,
            Err(error) => {
                dialling.failed = Some(error.clone());
                return Err(error);
            }
        };
        let pooled = Pooled {
            connection: connection.clone(),
            busy: Arc::default(),
            opened: std::time::Instant::now(),
        };
        // The other computer may have connected while this one was dialling;
        // the last one in is kept, and each computer uses the other's.
        self.pool
            .lock()
            .expect("connection pool lock is never poisoned")
            .insert(to.device, pooled.clone());
        // Both computers send requests on this one connection (only computers
        // that deflate know to), so answer the other one's here too.
        if let Some((handler, spawn)) = self.serving.get()
            && connection.alpn() == PEER_ALPN_DEFLATE
        {
            let tasks = spawn.clone();
            spawn(Box::pin(serve_requests(
                connection,
                handler,
                tasks,
                to.device,
                true,
                Link {
                    pool: Some(self.pool.clone()),
                    busy: pooled.busy.clone(),
                    intake: self.intake.clone(),
                },
            )));
        }
        Ok(pooled)
    }

    /// One request and its answer on its own stream of `connection`.
    async fn exchange(
        connection: &iroh::endpoint::Connection,
        request: &PeerRequest,
        offload: &Offload,
    ) -> Result<PeerResponse, TransportError> {
        fn unreachable(error: impl std::fmt::Display) -> TransportError {
            TransportError::Unreachable(error.to_string())
        }
        let deflated = connection.alpn() == PEER_ALPN_DEFLATE;
        let (mut send, mut recv) = connection.open_bi().await.map_err(unreachable)?;
        let framed = frame_off(request, deflated, offload)
            .await
            .ok_or_else(|| TransportError::Protocol("message could not be packed".into()))?;
        send.write_all(&framed).await.map_err(unreachable)?;
        send.finish().map_err(unreachable)?;
        let bytes = recv
            .read_to_end(MAX_PEER_MESSAGE_BYTES)
            .await
            .map_err(|error| TransportError::Protocol(error.to_string()))?;
        if bytes.is_empty() {
            // The stream ended with no answer on it: whatever was answering
            // stopped (a computer shutting down or starting again).
            return Err(TransportError::Unreachable("no answer".into()));
        }
        unframe_off(bytes, deflated, MAX_PEER_MESSAGE_BYTES, offload).await
    }

    /// The public key for a device secret, without binding anything.
    pub fn device_for(device_secret: &[u8; 32]) -> DeviceId {
        DeviceId(*SecretKey::from_bytes(device_secret).public().as_bytes())
    }

    fn target(to: &PeerAddress) -> Result<EndpointAddr, TransportError> {
        let key = PublicKey::from_bytes(to.device.as_bytes())
            .map_err(|error| TransportError::Unreachable(error.to_string()))?;
        let mut addrs = Vec::new();
        if let Some(relay) = &to.relay
            && let Ok(url) = RelayUrl::from_str(relay)
        {
            addrs.push(TransportAddr::Relay(url));
        }
        addrs.extend(
            to.addrs
                .iter()
                .filter_map(|text| text.parse().ok())
                .map(TransportAddr::Ip),
        );
        Ok(EndpointAddr::from_parts(key, addrs))
    }
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, TransportError> {
    serde_json::from_slice(bytes).map_err(|error| TransportError::Protocol(error.to_string()))
}

fn encode<T: serde::Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).expect("peer messages are plain serialisable data")
}

/// One message as it travels: JSON, deflated when both computers agreed to it.
#[cfg(test)]
fn frame<T: serde::Serialize>(value: &T, deflated: bool) -> Vec<u8> {
    let json = encode(value);
    if deflated { deflate(&json) } else { json }
}

/// [`frame`], with a large message deflated off the async threads. `None` when
/// that work was lost (see [`Offload::run`]).
async fn frame_off<T: serde::Serialize>(
    value: &T,
    deflated: bool,
    offload: &Offload,
) -> Option<Vec<u8>> {
    let json = encode(value);
    if !deflated {
        Some(json)
    } else if json.len() < HEAVY_FRAME_BYTES {
        Some(deflate(&json))
    } else {
        offload.run(move || deflate(&json)).await
    }
}

/// [`unframe_within`], with a large message unpacked and read off the async
/// threads.
async fn unframe_off<T: serde::de::DeserializeOwned + Send + 'static>(
    bytes: Vec<u8>,
    deflated: bool,
    max_bytes: usize,
    offload: &Offload,
) -> Result<T, TransportError> {
    let heavy = if deflated {
        HEAVY_PACKED_BYTES
    } else {
        HEAVY_FRAME_BYTES
    };
    if bytes.len() < heavy {
        return unframe_within(&bytes, deflated, max_bytes);
    }
    offload
        .run(move || unframe_within(&bytes, deflated, max_bytes))
        .await
        .unwrap_or_else(|| Err(TransportError::Protocol("message could not be read".into())))
}

fn deflate(json: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    // The default level, not the fastest: some deflate backends skip the coding
    // step at their fastest level, and that step is all that shrinks hex.
    let mut packer = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    packer
        .write_all(json)
        .and_then(|()| packer.finish())
        .expect("writing to memory cannot fail")
}

/// Reads one message. A deflated frame is never unpacked beyond the largest
/// message allowed, however small it was made to look on the wire.
#[cfg(test)]
fn unframe<T: serde::de::DeserializeOwned>(
    bytes: &[u8],
    deflated: bool,
) -> Result<T, TransportError> {
    unframe_within(bytes, deflated, MAX_PEER_MESSAGE_BYTES)
}

/// [`unframe`] with a smaller ceiling, for a computer that is not known yet.
fn unframe_within<T: serde::de::DeserializeOwned>(
    bytes: &[u8],
    deflated: bool,
    max_bytes: usize,
) -> Result<T, TransportError> {
    use std::io::Read as _;
    if !deflated {
        return decode(bytes);
    }
    let limit = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    let mut json = Vec::new();
    flate2::read::DeflateDecoder::new(bytes)
        .take(limit.saturating_add(1))
        .read_to_end(&mut json)
        .map_err(|error| TransportError::Protocol(error.to_string()))?;
    if json.len() > max_bytes {
        return Err(TransportError::Protocol("message too large".into()));
    }
    decode(&json)
}

/// Records every computer discovery reports, with its announced tag, until shutdown.
async fn listen_nearby(
    nearby: iroh_mdns_address_lookup::MdnsAddressLookup,
    heard: Arc<std::sync::Mutex<std::collections::BTreeMap<DeviceId, Heard>>>,
    me: DeviceId,
) {
    use n0_future::StreamExt as _;
    let mut events = nearby.subscribe().await;
    while let Some(event) = events.next().await {
        let mut table = heard.lock().expect("nearby table lock is never poisoned");
        match event {
            iroh_mdns_address_lookup::DiscoveryEvent::Discovered { endpoint_info, .. } => {
                let device = DeviceId(*endpoint_info.endpoint_id.as_bytes());
                if device == me {
                    continue;
                }
                let tag = endpoint_info
                    .data
                    .user_data()
                    .map(|tag| tag.as_ref().to_owned());
                let addr = endpoint_info.to_endpoint_addr();
                table.insert(
                    device,
                    Heard {
                        seen: std::time::Instant::now(),
                        address: PeerAddress {
                            device,
                            relay: addr.relay_urls().next().map(ToString::to_string),
                            addrs: addr.ip_addrs().map(ToString::to_string).collect(),
                        },
                        tag,
                    },
                );
            }
            iroh_mdns_address_lookup::DiscoveryEvent::Expired { endpoint_id } => {
                table.remove(&DeviceId(*endpoint_id.as_bytes()));
            }
            // Newer kinds of discovery news carry nothing a code needs.
            _ => {}
        }
    }
    // A terminated discovery stream cannot expire previously heard peers.
    // Stale addresses must not turn a network failure into a bad-code error.
    heard
        .lock()
        .expect("nearby table lock is never poisoned")
        .clear();
    tracing::info!("nearby discovery ended; invite links remain available");
}

/// What the task answering one connection's requests shares with the rest.
struct Link {
    /// The pool the connection is in, when it is one this computer also sends
    /// its own requests on.
    pool: Option<Pool>,
    /// Requests travelling on the connection in either direction.
    busy: Arc<std::sync::atomic::AtomicUsize>,
    intake: Arc<Intake>,
}

/// Accepts every request on one connection until the other computer closes it.
async fn serve_connection(
    incoming: iroh::endpoint::Incoming,
    handler: Arc<dyn PeerHandler>,
    gossip: iroh_gossip::Gossip,
    spawn: Spawn,
    pool: Pool,
    admitted: Admitted,
) {
    let connection = match incoming.await {
        Ok(connection) => connection,
        Err(error) => {
            tracing::debug!(%error, "incoming group connection failed");
            return;
        }
    };
    if connection.alpn() == iroh_gossip::ALPN {
        if let Err(error) = gossip.handle_connection(connection).await {
            tracing::debug!(%error, "gossip connection ended");
        }
        return;
    }
    let from = DeviceId(*connection.remote_id().as_bytes());
    let deflated = connection.alpn() == PEER_ALPN_DEFLATE;
    let link = if deflated {
        Link {
            busy: adopt(&pool, from, &connection),
            pool: Some(pool),
            intake: admitted.0.clone(),
        }
    } else {
        Link {
            pool: None,
            busy: Arc::default(),
            intake: admitted.0.clone(),
        }
    };
    serve_requests(connection, handler, spawn, from, deflated, link).await;
}

/// Answers every request arriving on `connection` until it closes. Each request
/// gets its own task: everything between two computers shares one connection,
/// and a small question must not wait behind a large document, nor may one
/// abandoned request end the connection for the rest.
async fn serve_requests(
    connection: iroh::endpoint::Connection,
    handler: Arc<dyn PeerHandler>,
    spawn: Spawn,
    from: DeviceId,
    deflated: bool,
    link: Link,
) {
    while let Ok((mut send, mut recv)) = connection.accept_bi().await {
        let travelling = Travelling::start(&link.busy);
        let arrived = if handler.knows(from).await {
            Arrived::Unread
        } else {
            // A computer nobody here knows: its request is read here, before
            // the next of its streams is taken, and only up to a small size.
            // So one stranger holds one small request at a time, not sixteen
            // large ones. Answering still happens on its own task.
            let max = link.intake.limits.max_unknown_bytes;
            match read_request(&mut recv, &link.intake, max).await {
                Ok((bytes, held)) => Arrived::Read(bytes, held, max),
                Err(why) => {
                    refuse_stream(&mut send, &mut recv, &why);
                    continue;
                }
            }
        };
        spawn(Box::pin(serve_request(
            send,
            recv,
            handler.clone(),
            from,
            deflated,
            travelling,
            link.intake.clone(),
            arrived,
        )));
    }
    if let Some(pool) = &link.pool {
        forget(pool, &from, &connection);
    }
}

/// The stream error code for a request this computer would not wait for or
/// could not make room for. The caller sees its request fail and may try again.
const REFUSED_STREAM: u32 = 1;

/// Why a request was not read to its end.
#[derive(Debug, PartialEq, Eq)]
enum Unread {
    /// It did not arrive in the time its size allows.
    TooSlow,
    /// Requests already arriving hold all the memory set aside for them.
    NoRoom,
    /// It is larger than any message may be.
    TooLarge,
    /// The stream or connection ended first.
    Broken,
}

/// Reads one request, holding no more and waiting no longer than [`Limits`]
/// allow. The returned [`Reading`] keeps its bytes counted until dropped.
async fn read_request(
    recv: &mut iroh::endpoint::RecvStream,
    intake: &Arc<Intake>,
    max_bytes: usize,
) -> Result<(Vec<u8>, Reading), Unread> {
    const CHUNK: usize = 64 * 1024;
    const MIB: usize = 1024 * 1024;
    let limits = intake.limits;
    let started = std::time::Instant::now();
    let mut held = Reading {
        intake: intake.clone(),
        bytes: 0,
    };
    let mut bytes = Vec::new();
    loop {
        let mebibytes = u32::try_from(bytes.len().div_ceil(MIB)).unwrap_or(u32::MAX);
        let allowed = limits
            .read_base
            .saturating_add(limits.read_per_mib.saturating_mul(mebibytes));
        let left = allowed.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Err(Unread::TooSlow);
        }
        let chunk = match n0_future::time::timeout(left, recv.read_chunk(CHUNK)).await {
            Err(_) => return Err(Unread::TooSlow),
            Ok(Err(_)) => return Err(Unread::Broken),
            Ok(Ok(None)) => return Ok((bytes, held)),
            Ok(Ok(Some(chunk))) => chunk,
        };
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return Err(Unread::TooLarge);
        }
        if !intake.reserve(&mut held, chunk.len()) {
            return Err(Unread::NoRoom);
        }
        bytes.extend_from_slice(&chunk);
    }
}

/// How much of a request is here when its task starts.
enum Arrived {
    /// Nothing yet: a known computer's request is read on its own task.
    Unread,
    /// All of it, read before the task started, with the ceiling it was held to.
    Read(Vec<u8>, Reading, usize),
}

/// Lets go of a stream whose request was not read to its end, so the sender
/// stops sending and nothing more of it is held here.
fn refuse_stream(
    send: &mut iroh::endpoint::SendStream,
    recv: &mut iroh::endpoint::RecvStream,
    why: &Unread,
) {
    tracing::debug!(?why, "group request could not be read");
    let _ = recv.stop(REFUSED_STREAM.into());
    let _ = send.reset(REFUSED_STREAM.into());
}

/// Answers one request on its own stream.
#[expect(
    clippy::too_many_arguments,
    reason = "one task's whole input; a struct would only be built to be taken apart"
)]
async fn serve_request(
    mut send: iroh::endpoint::SendStream,
    mut recv: iroh::endpoint::RecvStream,
    handler: Arc<dyn PeerHandler>,
    from: DeviceId,
    deflated: bool,
    _travelling: Travelling,
    intake: Arc<Intake>,
    arrived: Arrived,
) {
    let read = match arrived {
        Arrived::Read(bytes, held, max) => Ok((bytes, held, max)),
        Arrived::Unread => read_request(&mut recv, &intake, MAX_PEER_MESSAGE_BYTES)
            .await
            .map(|(bytes, held)| (bytes, held, MAX_PEER_MESSAGE_BYTES)),
    };
    let request = match read {
        // The bytes stay counted until the request is unpacked from them.
        Ok((bytes, _held, max)) => {
            unframe_off::<PeerRequest>(bytes, deflated, max, &intake.offload).await
        }
        Err(why) => {
            refuse_stream(&mut send, &mut recv, &why);
            return;
        }
    };
    let response = match request {
        Ok(request) => handler.handle(from, request).await,
        Err(_) => PeerResponse::Refused {
            reason: sovra_core::group::Refusal::Malformed,
        },
    };
    let Some(framed) = frame_off(&response, deflated, &intake.offload).await else {
        tracing::debug!("group answer could not be packed");
        let _ = send.reset(REFUSED_STREAM.into());
        return;
    };
    if send.write_all(&framed).await.is_err() || send.finish().is_err() {
        tracing::debug!("group answer could not be sent");
    }
}

/// Hands every message on one joined topic to `handler` until the topic closes,
/// then forgets the topic (by dropping `joined`) so it can be joined again.
async fn listen_topic<E: std::fmt::Display>(
    mut receiver: impl n0_future::Stream<Item = Result<iroh_gossip::Event, E>> + Unpin,
    handler: Arc<dyn sovra_core::group::GossipHandler>,
    joined: Joining,
) {
    use n0_future::StreamExt as _;
    let _joined = joined;
    while let Some(event) = receiver.next().await {
        match event {
            Ok(iroh_gossip::Event::Received(message)) => {
                handler.received(message.content.to_vec()).await;
            }
            Ok(_) => {}
            Err(error) => {
                tracing::debug!(%error, "broadcast topic closed");
                return;
            }
        }
    }
}

#[async_trait::async_trait]
impl GroupTransport for Mesh {
    async fn use_relay(&self, relay: Option<String>) -> Result<(), String> {
        if self.reach == Reach::LocalOnly {
            return Err(
                "this computer was started in same-network mode, which uses no relay".into(),
            );
        }
        let wanted: Vec<RelayUrl> = match relay {
            Some(relay) => vec![RelayUrl::from_str(&relay).map_err(|error| error.to_string())?],
            None => iroh::RelayMode::Default.relay_map().urls(),
        };
        let current = self
            .relays
            .lock()
            .expect("relay list lock is never poisoned")
            .clone();
        // Add the new relays before dropping the old, so this computer is never
        // left without one in between.
        for url in wanted.iter().filter(|url| !current.contains(url)) {
            self.endpoint
                .insert_relay(url.clone(), Arc::new(iroh::RelayConfig::from(url.clone())))
                .await;
        }
        for url in current.iter().filter(|url| !wanted.contains(url)) {
            self.endpoint.remove_relay(url).await;
        }
        tracing::info!(relays = wanted.len(), "group relays changed");
        *self
            .relays
            .lock()
            .expect("relay list lock is never poisoned") = wanted;
        Ok(())
    }

    async fn gossip_join(
        &self,
        topic: [u8; 32],
        peers: Vec<PeerAddress>,
        handler: Arc<dyn sovra_core::group::GossipHandler>,
        spawn: Spawn,
    ) {
        let mut ids = Vec::new();
        for peer in &peers {
            if let Ok(addr) = Self::target(peer) {
                ids.push(addr.id);
                self.known.add_endpoint_info(addr);
            }
        }
        // The topic's place is taken before subscribing, so two joins at the
        // same moment cannot both subscribe and deliver everything twice.
        let joining = {
            static NEXT_JOIN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let mut topics = self
                .topics
                .lock()
                .expect("topic table lock is never poisoned");
            if let Some(joined) = topics.get(&topic) {
                Err(joined.sender.clone())
            } else {
                let join = NEXT_JOIN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                topics.insert(topic, Topic { join, sender: None });
                Ok(Joining {
                    topics: self.topics.clone(),
                    topic,
                    join,
                })
            }
        };
        let joining = match joining {
            Ok(joining) => joining,
            Err(sender) => {
                // Still joining: these computers' addresses are known now, and
                // the next refresh adds them to the topic.
                if let Some(sender) = sender
                    && let Err(error) = sender.join_peers(ids).await
                {
                    tracing::debug!(%error, "couldn't add peers to the broadcast topic");
                }
                return;
            }
        };
        match self
            .gossip
            .subscribe(iroh_gossip::TopicId::from_bytes(topic), ids)
            .await
        {
            Ok(joined) => {
                let (sender, receiver) = joined.split();
                if let Some(joined) = self
                    .topics
                    .lock()
                    .expect("topic table lock is never poisoned")
                    .get_mut(&topic)
                    .filter(|joined| joined.join == joining.join)
                {
                    joined.sender = Some(sender);
                }
                spawn(Box::pin(listen_topic(receiver, handler, joining)));
            }
            Err(error) => tracing::debug!(%error, "couldn't join the broadcast topic"),
        }
    }

    async fn gossip_send(&self, topic: [u8; 32], message: Vec<u8>) {
        let sender = self
            .topics
            .lock()
            .expect("topic table lock is never poisoned")
            .get(&topic)
            .and_then(|joined| joined.sender.clone());
        if let Some(sender) = sender
            && let Err(error) = sender.broadcast(message.into()).await
        {
            tracing::debug!(%error, "broadcast not sent");
        }
    }

    fn this_device(&self) -> DeviceId {
        DeviceId(*self.endpoint.id().as_bytes())
    }

    fn sign(&self, message: &[u8]) -> Signature {
        Signature(self.secret.sign(message).to_bytes())
    }

    fn verifier(&self) -> Arc<dyn SignatureVerifier + Send + Sync> {
        Arc::new(Ed25519Verifier)
    }

    fn cipher(&self) -> Arc<dyn sovra_core::group::GroupCipher> {
        self.cipher.clone()
    }

    fn supports_nearby_pairing(&self) -> bool {
        self.nearby.is_some()
    }

    fn set_pairing_open(&self, hint: Option<u8>) {
        let tag = hint.and_then(|hint| format!("{PAIRING_TAG}{hint:x}").parse().ok());
        self.endpoint.set_user_data_for_address_lookup(tag);
    }

    async fn nearby_pairing(&self, hint: u8, listen_ms: u64) -> Vec<PeerAddress> {
        const POLL: std::time::Duration = std::time::Duration::from_millis(250);
        if self.nearby.is_none() {
            return Vec::new();
        }
        let wanted = format!("{PAIRING_TAG}{hint:x}");
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(listen_ms);
        loop {
            let now = std::time::Instant::now();
            let found: Vec<PeerAddress> = self
                .heard
                .lock()
                .expect("nearby table lock is never poisoned")
                .values()
                .filter(|heard| heard.matches(&wanted, now))
                .map(|heard| heard.address.clone())
                .collect();
            if !found.is_empty() || std::time::Instant::now() >= deadline {
                return found;
            }
            n0_future::time::sleep(POLL).await;
        }
    }

    fn address(&self) -> PeerAddress {
        peer_address(&self.endpoint)
    }

    fn offload_with(&self, run: RunBlocking) {
        // Given once, at start; a second one changes nothing.
        let _ = self.intake.offload.0.set(run);
    }

    async fn serve(&self, handler: Arc<dyn PeerHandler>, spawn: Spawn) {
        self.serving.set(Some((handler.clone(), spawn.clone())));
        // Keep the nearby table current on the runtime's own task.
        if let Some(nearby) = self.nearby.clone() {
            let heard = self.heard.clone();
            let me = self.this_device();
            spawn(Box::pin(listen_nearby(nearby, heard, me)));
        }
        while let Some(incoming) = self.endpoint.accept().await {
            // Anyone who knows this computer's key can connect, so the number
            // of connections is capped before anything else is done for one.
            let Some(admitted) = self.intake.admit() else {
                tracing::debug!("too many group connections; one was turned away");
                incoming.refuse();
                continue;
            };
            spawn(Box::pin(serve_connection(
                incoming,
                handler.clone(),
                self.gossip.clone(),
                spawn.clone(),
                self.pool.clone(),
                admitted,
            )));
        }
    }

    async fn request(
        &self,
        to: &PeerAddress,
        request: PeerRequest,
    ) -> Result<PeerResponse, TransportError> {
        if self.endpoint.is_closed() {
            return Err(TransportError::Closed);
        }
        // A pooled connection can die between two requests before this side has
        // noticed; one fresh connection settles whether the other computer is
        // really gone.
        let mut last = TransportError::Unreachable("no connection".into());
        for _attempt in 0..2 {
            let pooled = self.connection(to).await?;
            let mut flight = InFlight::start(&self.pool, to.device, pooled.clone());
            match Self::exchange(&pooled.connection, &request, &self.intake.offload).await {
                Ok(response) => {
                    flight.answered = true;
                    return Ok(response);
                }
                Err(error) => {
                    // Worth one more try on a connection that is open now: the
                    // old one closed, or went quiet without an answer.
                    let again = pooled.connection.close_reason().is_some()
                        || matches!(error, TransportError::Unreachable(_));
                    last = error;
                    drop(flight);
                    if !again {
                        break;
                    }
                }
            }
        }
        Err(last)
    }

    fn reachability(&self) -> Reachability {
        use iroh::Watcher as _;
        if matches!(self.reach, Reach::LocalOnly) {
            return Reachability::SameNetworkOnly;
        }
        if self
            .endpoint
            .home_relay_status()
            .get()
            .iter()
            .any(iroh::endpoint::RelayStatus::is_connected)
        {
            Reachability::Anywhere
        } else if self.started.elapsed() < CONNECTING_GRACE {
            Reachability::Connecting
        } else {
            Reachability::Offline
        }
    }

    async fn wait_until_reachable(&self, wait_ms: u64) {
        if matches!(self.reach, Reach::LocalOnly) {
            return;
        }
        let _ = n0_future::time::timeout(
            std::time::Duration::from_millis(wait_ms),
            self.endpoint.online(),
        )
        .await;
    }

    fn route_to(&self, device: &DeviceId) -> Option<Route> {
        let connection = self
            .pool
            .lock()
            .expect("connection pool lock is never poisoned")
            .get(device)
            .cloned()?
            .connection;
        if connection.close_reason().is_some() {
            return None;
        }
        let paths = connection.paths();
        let selected = paths.iter().find(iroh::endpoint::Path::is_selected)?;
        Some(if selected.is_relay() {
            Route::Relayed
        } else {
            Route::Direct
        })
    }

    async fn close(&self) {
        let open = std::mem::take(
            &mut *self
                .pool
                .lock()
                .expect("connection pool lock is never poisoned"),
        );
        for pooled in open.into_values() {
            pooled.connection.close(0u32.into(), b"done");
        }
        self.serving.set(None);
        self.endpoint.close().await;
    }
}

#[cfg(test)]
mod tests;

fn peer_address(endpoint: &Endpoint) -> PeerAddress {
    let addr = endpoint.addr();
    PeerAddress {
        device: DeviceId(*endpoint.id().as_bytes()),
        relay: addr.relay_urls().next().map(ToString::to_string),
        addrs: addr.ip_addrs().map(ToString::to_string).collect(),
    }
}
