//! Dedicated encrypted phone endpoint. The runtime owns deadlines and task limits.
//!
//! One QUIC endpoint per relay, all under this computer's one key. iroh keeps an endpoint
//! connected to a single home relay, and a phone makes first contact through *that* relay.
//! On a UAE 4G network the carrier cut every TLS handshake to n0's Singapore and Frankfurt
//! relays while the US relays worked, and this computer had picked Singapore: the phone could
//! never reach it. With an endpoint on every public relay the computer is reachable through
//! all of them at once, and a phone, which dials through every relay, gets in by whichever
//! one its network allows. Nothing extra is hosted; iroh then punches a direct path as usual.

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    str::FromStr as _,
    sync::Arc,
};

use iroh::{
    Endpoint, EndpointAddr, RelayMap, RelayMode, RelayUrl, SecretKey, TransportAddr, Watcher as _,
    address_lookup::{AddrFilter, DnsAddressLookup, PkarrPublisher, PkarrResolver},
    endpoint::{self, IdleTimeout, presets},
};
use n0_future::StreamExt as _;
use sovra_core::{
    group::{DeviceId, PeerAddress, TransportError},
    remote_control::{
        ErrorCode, IncomingRequest, MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES, PairingTicket,
        REMOTE_ALPN, RelayHealth, RemoteConnection, RemoteEndpoint, RemoteHandshake, RemoteReply,
        RemoteRequest, RemoteResponse,
    },
};

use crate::{Mesh, MeshError, Reach, peer_address};

/// How long `bind` may take in all, waiting for the first relay to connect so the pairing
/// code names a relay this computer is actually on. Opening the endpoints comes out of the
/// same allowance: on a slow start the wait is cut short instead of running past the
/// runtime's deadline, which would stop phone control from starting at all. iroh reports a relay only after a network check whose
/// probes time out at 3 s (measured 3.0–3.8 s), so the wait is longer than that and stays
/// under the runtime's 5 s setup deadline. Without one in time (no Internet) the code names
/// the first configured relay and the LAN addresses; phones dial every relay regardless.
const RELAY_WAIT: std::time::Duration = std::time::Duration::from_millis(4500);

/// Carrier and home NATs forget an idle UDP mapping within tens of seconds; a ping well
/// inside that keeps the phone's direct path open while it pauses between requests, so
/// the next request needs no new handshake through a relay. The phone pings too.
const KEEP_ALIVE: std::time::Duration = std::time::Duration::from_secs(10);
/// How long without any packet, pings included, before the transport gives a connection
/// up: several missed pings, so a phone in a tunnel or a lift comes back on the same
/// connection. The runtime closes a connection that sends no *request* sooner.
const IDLE: std::time::Duration = std::time::Duration::from_secs(60);

/// Independent endpoints and key: closing phone access never closes Groups.
#[derive(Debug)]
pub struct RemoteMesh {
    /// Never empty; one per relay (or one with none, for local reach). The first publishes
    /// this key's address record and supplies the LAN addresses in the pairing code. The
    /// others are its stand-ins on the remaining relays: same key, same protocol, so a phone
    /// arriving through any relay is accepted.
    endpoints: Vec<Endpoint>,
    /// The relays, in endpoint order. Empty for local reach.
    relays: Vec<RelayUrl>,
}

impl RemoteMesh {
    pub async fn bind(secret: [u8; 32], reach: Reach) -> Result<Self, MeshError> {
        Self::bind_keeping(secret, reach, None).await
    }

    /// Opens phone access again after the computer wakes.
    ///
    /// `preserve` is the address a phone already saved. The secret is this computer's
    /// device key, so the identity does not change, and the listener binds the same
    /// direct ports and still answers on that relay. A new port would leave a phone
    /// that is on the same Wi-Fi, with no relay, dialling an address nothing serves.
    pub async fn bind_keeping(
        secret: [u8; 32],
        reach: Reach,
        preserve: Option<&PeerAddress>,
    ) -> Result<Self, MeshError> {
        match reach {
            Reach::LocalOnly => Self::open_local(secret, preserve).await,
            // Relay-only reach is a Groups diagnostic; phone control already prefers relays.
            Reach::Internet | Reach::RelayOnly => {
                let mut relays = iroh::defaults::prod::default_relay_map().urls::<Vec<RelayUrl>>();
                remember_relay(&mut relays, preserve);
                Self::on_relays_within(secret, relays, RELAY_WAIT, preserve).await
            }
        }
    }

    async fn open_local(
        secret: [u8; 32],
        preserve: Option<&PeerAddress>,
    ) -> Result<Self, MeshError> {
        let sockets = listen_sockets(preserve);
        let endpoint =
            Self::open_keeping(secret, &sockets, || Endpoint::builder(presets::Minimal)).await?;
        Ok(Self {
            endpoints: vec![endpoint],
            relays: Vec::new(),
        })
    }

    /// Opens an endpoint per relay, then waits for the first relay to connect for whatever
    /// is left of `allowance`. The QR is encoded straight after: without the wait it names a
    /// relay this computer has not reached yet; with it, usually the nearest one.
    async fn on_relays_within(
        secret: [u8; 32],
        relays: Vec<RelayUrl>,
        allowance: std::time::Duration,
        preserve: Option<&PeerAddress>,
    ) -> Result<Self, MeshError> {
        let started = std::time::Instant::now();
        let mesh = Self::on_relays(secret, relays, preserve).await?;
        let left = allowance.saturating_sub(started.elapsed());
        let _ = n0_future::time::timeout(left, mesh.any_online()).await;
        Ok(mesh)
    }

    /// Pins phone control to relays you run instead of n0's (`SOVRA_REMOTE_RELAY`). Every
    /// pairing code names the first at once: it is known before it connects, so there is no
    /// startup wait. Phones follow the code and need no setting.
    pub async fn bind_pinned(
        secret: [u8; 32],
        relays: &[impl AsRef<str>],
    ) -> Result<Self, MeshError> {
        Self::bind_pinned_keeping(secret, relays, None).await
    }

    /// Same as [`Self::bind_pinned`], and the relay and direct ports in `preserve`
    /// stay dialable for a phone that already saved them.
    pub async fn bind_pinned_keeping(
        secret: [u8; 32],
        relays: &[impl AsRef<str>],
        preserve: Option<&PeerAddress>,
    ) -> Result<Self, MeshError> {
        let mut relays = relays
            .iter()
            .map(|relay| RelayUrl::from_str(relay.as_ref()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| MeshError::Bind(error.to_string()))?;
        remember_relay(&mut relays, preserve);
        if relays.is_empty() {
            return Err(MeshError::Bind("no relay to pin phone control to".into()));
        }
        Self::on_relays(secret, relays, preserve).await
    }

    /// One endpoint per relay. Each has exactly one relay in its map, so no two endpoints
    /// share one: a relay keeps a single connection per key and would make two of them take
    /// turns replacing each other.
    async fn on_relays(
        secret: [u8; 32],
        relays: Vec<RelayUrl>,
        preserve: Option<&PeerAddress>,
    ) -> Result<Self, MeshError> {
        // All at once: each start-up (socket, port mapping, network check) takes a moment,
        // and one after another they add up on a busy computer. Only the first endpoint
        // keeps the direct ports a phone already saved; the others are relay stand-ins
        // and each needs its own socket.
        let saved_ports = listen_sockets(preserve);
        let opened = n0_future::join_all(relays.iter().enumerate().map(|(index, relay)| {
            let relay = relay.clone();
            let sockets = if index == 0 {
                saved_ports.clone()
            } else {
                Vec::new()
            };
            async move {
                Self::open_keeping(secret, &sockets, move || Self::relay_builder(index, &relay))
                    .await
            }
        }))
        .await;
        let (endpoints, connected_relays) = partition_bound_endpoints(relays, opened)?;
        Ok(Self {
            endpoints,
            relays: connected_relays,
        })
    }

    /// The first endpoint publishes the address record. The others are stand-ins on
    /// the remaining relays: same key, one relay each, so two endpoints never share one.
    fn relay_builder(index: usize, relay: &RelayUrl) -> endpoint::Builder {
        let mut builder = Endpoint::builder(presets::N0)
            .relay_mode(RelayMode::Custom(RelayMap::from_iter([relay.clone()])))
            .clear_address_lookup();
        if index == 0 {
            // One address record per key, not one per relay. iroh's own publisher
            // puts only the relay in it; this computer's record also carries its direct
            // addresses, including the port its router mapped for it, so a phone that
            // can reach it directly dials it without any relay in the way. The record
            // is readable only by someone who already holds this key from a pairing
            // code, which also carried the same addresses. Each endpoint keeps its own
            // router port mapping: whichever carries the phone's connection punches
            // the direct path.
            builder = builder
                .address_lookup(PkarrPublisher::n0_dns().addr_filter(AddrFilter::unfiltered()))
                .address_lookup(PkarrResolver::n0_dns())
                .address_lookup(DnsAddressLookup::n0_dns());
        }
        builder
    }

    /// Binds `sockets` when a phone already has them. The port can still be held for
    /// a moment by the listener that just closed, so a preserved port is tried again.
    async fn open_keeping(
        secret: [u8; 32],
        sockets: &[SocketAddr],
        mut builder: impl FnMut() -> endpoint::Builder,
    ) -> Result<Endpoint, MeshError> {
        let exact = Self::open_attempts(secret, sockets, &mut builder).await;
        if exact.is_ok() || sockets.is_empty() {
            return exact;
        }
        // The saved IP may have gone (a VPN, a dock). The port is what the phone
        // dials; listening on every interface at that port still accepts it.
        let fallback = unspecified_sockets(sockets);
        if fallback == sockets {
            return exact;
        }
        match Self::open_attempts(secret, &fallback, &mut builder).await {
            Ok(endpoint) => Ok(endpoint),
            Err(_) => exact,
        }
    }

    async fn open_attempts(
        secret: [u8; 32],
        sockets: &[SocketAddr],
        builder: &mut impl FnMut() -> endpoint::Builder,
    ) -> Result<Endpoint, MeshError> {
        let attempts = if sockets.is_empty() { 1 } else { 40 };
        let mut last = None;
        for attempt in 0..attempts {
            // At first both families must open: an IPv6 port the closed listener still
            // holds would otherwise be left out for good, and a phone that saved it would
            // dial nothing. A computer that lost IPv6 opens without it after half a second.
            let every = attempt < attempts / 2;
            match Self::open(secret, builder(), sockets, every).await {
                Ok(endpoint) => return Ok(endpoint),
                Err(error) => {
                    last = Some(error);
                    if attempt + 1 < attempts {
                        n0_future::time::sleep(std::time::Duration::from_millis(25)).await;
                    }
                }
            }
        }
        Err(last.expect("a bind attempt was made"))
    }

    async fn open(
        secret: [u8; 32],
        builder: endpoint::Builder,
        sockets: &[SocketAddr],
        every: bool,
    ) -> Result<Endpoint, MeshError> {
        let idle =
            IdleTimeout::try_from(IDLE).map_err(|error| MeshError::Bind(error.to_string()))?;
        let mut builder = builder
            .secret_key(SecretKey::from_bytes(&secret))
            .alpns(vec![REMOTE_ALPN.to_vec()])
            .transport_config(
                endpoint::QuicTransportConfig::builder()
                    .max_concurrent_uni_streams(0u32.into())
                    .max_concurrent_bidi_streams(1u32.into())
                    .stream_receive_window(262_144u32.into())
                    .receive_window(262_144u32.into())
                    .keep_alive_interval(KEEP_ALIVE)
                    .max_idle_timeout(Some(idle))
                    .build(),
            );
        if !sockets.is_empty() {
            builder = builder.clear_ip_transports();
            for socket in sockets {
                builder = match *socket {
                    SocketAddr::V4(addr) => builder
                        .bind_addr(addr)
                        .map_err(|error| MeshError::Bind(error.to_string()))?,
                    SocketAddr::V6(addr) => builder
                        .bind_addr_with_opts(
                            addr,
                            endpoint::BindOpts::default().set_is_required(every),
                        )
                        .map_err(|error| MeshError::Bind(error.to_string()))?,
                };
            }
        }
        builder
            .bind()
            .await
            .map_err(|error| MeshError::Bind(error.to_string()))
    }

    fn primary(&self) -> &Endpoint {
        self.endpoints
            .first()
            .expect("a remote mesh always binds at least one endpoint")
    }

    /// Resolves once any endpoint is connected to its relay.
    async fn any_online(&self) {
        let mut online = n0_future::FuturesUnorderedBounded::from_iter(
            self.endpoints.iter().map(Endpoint::online),
        );
        online.next().await;
    }

    /// The first relay this computer is connected to right now, in endpoint order.
    fn connected_relay(&self) -> Option<RelayUrl> {
        self.endpoints.iter().find_map(|endpoint| {
            if endpoint.is_closed() {
                return None;
            }
            endpoint
                .home_relay_status()
                .get()
                .into_iter()
                .find(endpoint::RelayStatus::is_connected)
                .map(|status| status.url().clone())
        })
    }

    /// The pairing-code hints plus every relay this mesh is on: the computer being dialled
    /// may sit on any of them, and a phone's network may allow only some.
    fn target(&self, address: &PeerAddress) -> Result<EndpointAddr, TransportError> {
        let target = Mesh::target(address)?;
        let mut addrs: Vec<TransportAddr> = target.addrs.iter().cloned().collect();
        for relay in &self.relays {
            let relay = TransportAddr::Relay(relay.clone());
            if !addrs.contains(&relay) {
                addrs.push(relay);
            }
        }
        Ok(EndpointAddr::from_parts(target.id, addrs))
    }
}

#[derive(Debug)]
struct Handshake(endpoint::Incoming);

#[derive(Debug)]
struct Connection(endpoint::Connection);

// Cancelled runtime tasks must not leave a peer with an unowned open connection.
impl Drop for Connection {
    fn drop(&mut self) {
        self.0.close(0u32.into(), b"remote control ended");
    }
}

#[derive(Debug)]
struct Reply(endpoint::SendStream);

fn unreachable(error: impl std::fmt::Display) -> TransportError {
    TransportError::Unreachable(error.to_string())
}

fn encode<T: serde::Serialize>(value: &T, limit: usize) -> Result<Vec<u8>, TransportError> {
    let bytes = serde_json::to_vec(value)
        .map_err(|_| TransportError::Protocol("Could not encode remote message".into()))?;
    if bytes.len() > limit {
        return Err(TransportError::Protocol(
            "Remote message exceeds its size limit".into(),
        ));
    }
    Ok(bytes)
}

fn connection(
    connection: endpoint::Connection,
) -> Result<Arc<dyn RemoteConnection>, TransportError> {
    if connection.alpn() != REMOTE_ALPN {
        connection.close(0u32.into(), b"unsupported protocol");
        return Err(TransportError::Protocol(
            "Unsupported remote protocol".into(),
        ));
    }
    Ok(Arc::new(Connection(connection)))
}

#[async_trait::async_trait]
impl RemoteEndpoint for RemoteMesh {
    fn listening_sockets(&self) -> Vec<SocketAddr> {
        self.primary().bound_sockets()
    }

    fn online(&self) -> Option<bool> {
        (!self.relays.is_empty()).then(|| self.connected_relay().is_some())
    }

    fn relay_health(&self) -> Option<RelayHealth> {
        if self.relays.is_empty() {
            return None;
        }
        let is_up = |endpoint: &Endpoint| {
            !endpoint.is_closed()
                && endpoint
                    .home_relay_status()
                    .get()
                    .into_iter()
                    .any(|status| status.is_connected())
        };
        let connected = self
            .endpoints
            .iter()
            .filter(|endpoint| is_up(endpoint))
            .count();
        let primary_connected = self.endpoints.first().is_some_and(is_up);
        Some(RelayHealth {
            total: self.relays.len(),
            connected,
            primary_connected,
        })
    }

    async fn notify_network_change(&self) {
        n0_future::join_all(
            self.endpoints
                .iter()
                .filter(|endpoint| !endpoint.is_closed())
                .map(Endpoint::network_change),
        )
        .await;
    }

    fn network_fingerprint(&self) -> Option<u64> {
        let interfaces = if_addrs::get_if_addrs().ok()?;
        let mut addrs: Vec<IpAddr> = interfaces
            .into_iter()
            .filter(|interface| !interface.is_loopback() && interface.is_oper_up())
            .map(|interface| interface.ip())
            .collect();
        addrs.sort();
        addrs.dedup();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for addr in addrs {
            std::hash::Hash::hash(&addr, &mut hasher);
        }
        Some(std::hash::Hasher::finish(&hasher))
    }

    fn address(&self) -> PeerAddress {
        let mut address = peer_address(self.primary());
        // macOS can reach a connected phone on a point-to-point IPv6 interface
        // even when iroh reports only IPv4. Include the same route in the
        // invitation and each authenticated Hello, or switching back loses it.
        #[cfg(target_os = "macos")]
        if let Ok(interfaces) = if_addrs::get_if_addrs() {
            let direct = interfaces
                .into_iter()
                .filter(|interface| interface.is_p2p() && interface.is_oper_up())
                .map(|interface| interface.ip());
            add_private_routes(&mut address.addrs, &self.primary().bound_sockets(), direct);
        }
        // Name a relay this computer is on; before any connects, the first configured one.
        // Phones dial every public relay anyway, so the name only needs to be a real one.
        address.relay = self
            .connected_relay()
            .or_else(|| self.relays.first().cloned())
            .map(|relay| relay.to_string());
        // A computer with many network adapters (container bridges, a VPN, several IPv6
        // addresses each) has more addresses than a pairing code may carry.
        PairingTicket::fit_addresses(&mut address.addrs);
        address
    }

    /// The next phone arriving at any endpoint. One endpoint closing does not tear
    /// down phone access; `Closed` is returned only once every endpoint has closed.
    async fn accept(&self) -> Result<Box<dyn RemoteHandshake>, TransportError> {
        let mut accepts = n0_future::FuturesUnorderedBounded::from_iter(
            self.endpoints
                .iter()
                .filter(|endpoint| !endpoint.is_closed())
                .map(Endpoint::accept),
        );
        while let Some(incoming) = accepts.next().await {
            if let Some(incoming) = incoming {
                return Ok(Box::new(Handshake(incoming)));
            }
            tracing::warn!(
                "a phone relay endpoint stopped accepting; continuing on remaining endpoints"
            );
        }
        Err(TransportError::Closed)
    }

    async fn connect(
        &self,
        address: &PeerAddress,
    ) -> Result<Arc<dyn RemoteConnection>, TransportError> {
        let established = self
            .primary()
            .connect(self.target(address)?, REMOTE_ALPN)
            .await
            .map_err(unreachable)?;
        connection(established)
    }

    async fn close(&self) {
        n0_future::join_all(self.endpoints.iter().map(Endpoint::close)).await;
    }
}

#[async_trait::async_trait]
impl RemoteHandshake for Handshake {
    async fn complete(self: Box<Self>) -> Result<Arc<dyn RemoteConnection>, TransportError> {
        connection(self.0.await.map_err(unreachable)?)
    }
}

#[async_trait::async_trait]
impl RemoteConnection for Connection {
    fn peer(&self) -> DeviceId {
        DeviceId(*self.0.remote_id().as_bytes())
    }

    async fn receive(&self) -> Result<IncomingRequest, TransportError> {
        let (send, mut recv) = self.0.accept_bi().await.map_err(unreachable)?;
        let bytes = recv.read_to_end(MAX_REQUEST_BYTES).await.map_err(|_| {
            TransportError::Protocol("Remote request is incomplete or too large".into())
        })?;
        if let Ok(request) = serde_json::from_slice(&bytes) {
            Ok(IncomingRequest {
                request,
                reply: Box::new(Reply(send)),
            })
        } else {
            Box::new(Reply(send))
                .send(RemoteResponse::Error {
                    code: ErrorCode::InvalidRequest,
                    message: "Malformed remote request.".into(),
                    detail: None,
                })
                .await?;
            Err(TransportError::Protocol("Malformed remote request".into()))
        }
    }

    async fn request(&self, request: &RemoteRequest) -> Result<RemoteResponse, TransportError> {
        let bytes = encode(request, MAX_REQUEST_BYTES)?;
        let (mut send, mut recv) = self.0.open_bi().await.map_err(unreachable)?;
        send.write_all(&bytes).await.map_err(unreachable)?;
        send.finish().map_err(unreachable)?;
        let bytes = recv.read_to_end(MAX_RESPONSE_BYTES).await.map_err(|_| {
            TransportError::Protocol("Remote reply is incomplete or too large".into())
        })?;
        serde_json::from_slice(&bytes)
            .map_err(|_| TransportError::Protocol("Malformed remote reply".into()))
    }

    fn revoke(&self) {
        self.0.close(0x5356u32.into(), b"pairing revoked");
    }

    fn close(&self) {
        self.0.close(0u32.into(), b"remote control ended");
    }
}

#[async_trait::async_trait]
impl RemoteReply for Reply {
    async fn send(mut self: Box<Self>, response: RemoteResponse) -> Result<(), TransportError> {
        let bytes = encode(&response, MAX_RESPONSE_BYTES)?;
        self.0.write_all(&bytes).await.map_err(unreachable)?;
        self.0.finish().map_err(unreachable)?;
        // A malformed request closes its connection next. Wait for acknowledgement
        // so that close cannot discard the typed error still in the send buffer.
        // The runtime wraps this entire operation in its write deadline.
        if self.0.stopped().await.map_err(unreachable)?.is_some() {
            return Err(TransportError::Closed);
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn add_private_routes(
    hints: &mut Vec<String>,
    sockets: &[SocketAddr],
    ips: impl IntoIterator<Item = IpAddr>,
) {
    for ip in ips {
        let IpAddr::V6(v6) = ip else { continue };
        if !v6.is_unique_local() {
            continue;
        }
        if let Some(socket) = sockets.iter().find(|socket| {
            socket.is_ipv6()
                && socket.port() != 0
                && (socket.ip().is_unspecified() || socket.ip() == ip)
        }) {
            hints.push(SocketAddr::new(ip, socket.port()).to_string());
        }
    }
}

/// One wildcard socket per address family, on the port this computer was actually
/// bound to.
///
/// The address a phone saved names the LAN socket and, once iroh has mapped a
/// port, that mapped port too. Both are IPv4, so binding each one is a second
/// default route and iroh refuses it (`DuplicateDefaultAddr`). The mapped port
/// is not a socket here. Listening on `0.0.0.0` (and `[::]` when a local IPv6
/// port was saved) at the local port still accepts the address the phone dials.
fn listen_sockets(preserve: Option<&PeerAddress>) -> Vec<SocketAddr> {
    let Some(address) = preserve else {
        return Vec::new();
    };
    let mut parsed = Vec::new();
    for text in &address.addrs {
        let Ok(socket) = text.parse::<SocketAddr>() else {
            continue;
        };
        if socket.port() == 0 || parsed.contains(&socket) {
            continue;
        }
        parsed.push(socket);
    }
    let mut sockets = Vec::new();
    if let Some(port) = local_port(&parsed, true) {
        sockets.push(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port));
    }
    if let Some(port) = local_port(&parsed, false) {
        sockets.push(SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port));
    }
    sockets
}

/// The port of a local bind in this family. A public address is the router's
/// mapped port, so it loses to a private, link-local, or loopback one.
fn local_port(sockets: &[SocketAddr], ipv4: bool) -> Option<u16> {
    let same: Vec<&SocketAddr> = sockets
        .iter()
        .filter(|socket| socket.is_ipv4() == ipv4)
        .collect();
    same.iter()
        .find(|socket| is_local_bind(socket.ip()))
        .or_else(|| same.first())
        .map(|socket| socket.port())
}

fn is_local_bind(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified()
        }
        IpAddr::V6(ip) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_unicast_link_local()
                || (ip.segments()[0] & 0xfe00) == 0xfc00
        }
    }
}

/// Same ports, on every interface, for when the saved IP is no longer assigned.
fn unspecified_sockets(sockets: &[SocketAddr]) -> Vec<SocketAddr> {
    let mut fallback = Vec::new();
    for socket in sockets {
        let unspecified = SocketAddr::new(
            if socket.is_ipv4() {
                IpAddr::V4(Ipv4Addr::UNSPECIFIED)
            } else {
                IpAddr::V6(Ipv6Addr::UNSPECIFIED)
            },
            socket.port(),
        );
        if !fallback.contains(&unspecified) {
            fallback.push(unspecified);
        }
    }
    fallback
}

/// A phone dials the relay it saved. Keep answering there even if this computer's
/// relay list has since changed.
fn remember_relay(relays: &mut Vec<RelayUrl>, preserve: Option<&PeerAddress>) {
    let Some(text) = preserve.and_then(|address| address.relay.as_deref()) else {
        return;
    };
    let Ok(relay) = RelayUrl::from_str(text) else {
        return;
    };
    if !relays.contains(&relay) {
        relays.insert(0, relay);
    }
}

/// Keeps every endpoint that bound, aligned with its relay, and fails only when
/// none could bind.
fn partition_bound_endpoints<T>(
    relays: Vec<RelayUrl>,
    opened: Vec<Result<T, MeshError>>,
) -> Result<(Vec<T>, Vec<RelayUrl>), MeshError> {
    let mut endpoints = Vec::with_capacity(opened.len());
    let mut bound_relays = Vec::with_capacity(opened.len());
    let mut last_error = None;
    for (relay, result) in relays.into_iter().zip(opened) {
        match result {
            Ok(endpoint) => {
                endpoints.push(endpoint);
                bound_relays.push(relay);
            }
            Err(error) => {
                tracing::warn!(%relay, %error, "could not bind phone endpoint for relay; continuing with remaining relays");
                last_error = last_error.or(Some(error));
            }
        }
    }
    if endpoints.is_empty() {
        return Err(last_error.unwrap_or_else(|| MeshError::Bind("no relay endpoint bound".into())));
    }
    Ok((endpoints, bound_relays))
}

#[cfg(test)]
mod tests;
