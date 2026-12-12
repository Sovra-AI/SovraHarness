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
    net::{Ipv4Addr, SocketAddr},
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
        REMOTE_ALPN, RemoteConnection, RemoteEndpoint, RemoteHandshake, RemoteReply, RemoteRequest,
        RemoteResponse,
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
        Self::bind_on(secret, reach, None).await
    }

    /// Like `bind`, on the UDP port an earlier endpoint had (see `port`). A phone with
    /// no relay or address lookup knows only `ip:port`, so reopening on another port
    /// would lose it. Takes any free port if that one has been taken meanwhile.
    pub async fn bind_on(
        secret: [u8; 32],
        reach: Reach,
        port: Option<u16>,
    ) -> Result<Self, MeshError> {
        if port.is_some() {
            match Self::bind_exactly(secret, reach, port).await {
                Ok(mesh) => return Ok(mesh),
                Err(error) => tracing::warn!(%error, "earlier phone port unavailable"),
            }
        }
        Self::bind_exactly(secret, reach, None).await
    }

    async fn bind_exactly(
        secret: [u8; 32],
        reach: Reach,
        port: Option<u16>,
    ) -> Result<Self, MeshError> {
        match reach {
            Reach::LocalOnly => {
                let builder = Endpoint::builder(presets::Minimal);
                let endpoint = Self::open(secret, on_port(builder, port)?).await?;
                Ok(Self {
                    endpoints: vec![endpoint],
                    relays: Vec::new(),
                })
            }
            // Relay-only reach is a Groups diagnostic; phone control already prefers relays.
            Reach::Internet | Reach::RelayOnly => {
                let relays = iroh::defaults::prod::default_relay_map().urls::<Vec<RelayUrl>>();
                Self::on_relays_within(secret, relays, RELAY_WAIT, port).await
            }
        }
    }

    /// Opens an endpoint per relay, then waits for the first relay to connect for whatever
    /// is left of `allowance`. The QR is encoded straight after: without the wait it names a
    /// relay this computer has not reached yet; with it, usually the nearest one.
    async fn on_relays_within(
        secret: [u8; 32],
        relays: Vec<RelayUrl>,
        allowance: std::time::Duration,
        port: Option<u16>,
    ) -> Result<Self, MeshError> {
        let started = std::time::Instant::now();
        let mesh = Self::on_relays(secret, relays, port).await?;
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
        Self::bind_pinned_on(secret, relays, None).await
    }

    /// Like `bind_pinned`, preferring an earlier endpoint's port as `bind_on` does.
    pub async fn bind_pinned_on(
        secret: [u8; 32],
        relays: &[impl AsRef<str>],
        port: Option<u16>,
    ) -> Result<Self, MeshError> {
        let relays = relays
            .iter()
            .map(|relay| RelayUrl::from_str(relay.as_ref()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| MeshError::Bind(error.to_string()))?;
        if relays.is_empty() {
            return Err(MeshError::Bind("no relay to pin phone control to".into()));
        }
        if port.is_some() {
            match Self::on_relays(secret, relays.clone(), port).await {
                Ok(mesh) => return Ok(mesh),
                Err(error) => tracing::warn!(%error, "earlier phone port unavailable"),
            }
        }
        Self::on_relays(secret, relays, None).await
    }

    /// The IPv4 UDP port phones dial directly.
    pub fn port(&self) -> Option<u16> {
        self.primary()
            .bound_sockets()
            .into_iter()
            .find(SocketAddr::is_ipv4)
            .map(|address| address.port())
    }

    /// One endpoint per relay. Each has exactly one relay in its map, so no two endpoints
    /// share one: a relay keeps a single connection per key and would make two of them take
    /// turns replacing each other.
    async fn on_relays(
        secret: [u8; 32],
        relays: Vec<RelayUrl>,
        port: Option<u16>,
    ) -> Result<Self, MeshError> {
        // All at once: each start-up (socket, port mapping, network check) takes a moment,
        // and one after another they add up on a busy computer.
        let opened = n0_future::join_all(relays.iter().enumerate().map(|(index, relay)| {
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
            // The first endpoint supplies the direct addresses, so it keeps the port.
            let builder = on_port(builder, port.filter(|_| index == 0));
            async move { Self::open(secret, builder?).await }
        }))
        .await;
        let mut endpoints = Vec::with_capacity(opened.len());
        let mut failed = None;
        for endpoint in opened {
            match endpoint {
                Ok(endpoint) => endpoints.push(endpoint),
                Err(error) => failed = failed.or(Some(error)),
            }
        }
        if let Some(error) = failed {
            // The ones that did open are closed, not left half running.
            n0_future::join_all(endpoints.iter().map(Endpoint::close)).await;
            return Err(error);
        }
        Ok(Self { endpoints, relays })
    }

    async fn open(secret: [u8; 32], builder: endpoint::Builder) -> Result<Endpoint, MeshError> {
        let idle =
            IdleTimeout::try_from(IDLE).map_err(|error| MeshError::Bind(error.to_string()))?;
        builder
            .secret_key(SecretKey::from_bytes(&secret))
            .alpns(vec![REMOTE_ALPN.to_vec()])
            .transport_config(
                endpoint::QuicTransportConfig::builder()
                    .max_concurrent_uni_streams(0u32.into())
                    .max_concurrent_bidi_streams(1u32.into())
                    .stream_receive_window(32768u32.into())
                    .receive_window(32768u32.into())
                    .keep_alive_interval(KEEP_ALIVE)
                    .max_idle_timeout(Some(idle))
                    .build(),
            )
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

/// Asks for a particular IPv4 port; without one the system picks.
fn on_port(builder: endpoint::Builder, port: Option<u16>) -> Result<endpoint::Builder, MeshError> {
    match port {
        Some(port) => builder
            .bind_addr(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))
            .map_err(|error| MeshError::Bind(error.to_string())),
        None => Ok(builder),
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
    fn online(&self) -> Option<bool> {
        (!self.relays.is_empty()).then(|| self.connected_relay().is_some())
    }

    fn address(&self) -> PeerAddress {
        let mut address = peer_address(self.primary());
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

    /// The next phone arriving at any endpoint. Dropping the other endpoints' pending
    /// accepts loses nothing: an incoming handshake is only taken once it is returned.
    async fn accept(&self) -> Result<Box<dyn RemoteHandshake>, TransportError> {
        let mut accepts = n0_future::FuturesUnorderedBounded::from_iter(
            self.endpoints.iter().map(Endpoint::accept),
        );
        accepts
            .next()
            .await
            .flatten()
            .map(|incoming| Box::new(Handshake(incoming)) as Box<dyn RemoteHandshake>)
            .ok_or(TransportError::Closed)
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

#[cfg(test)]
mod tests;
