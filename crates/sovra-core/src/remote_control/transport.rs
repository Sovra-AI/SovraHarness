//! Runtime-independent transport ports. The runtime owns tasks and deadlines.

use std::sync::Arc;

use crate::group::{DeviceId, PeerAddress, TransportError};

use super::{RemoteRequest, RemoteResponse};

/// Per-relay connection health reported by a remote endpoint.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RelayHealth {
    /// Number of configured relay endpoints.
    pub total: usize,
    /// Number of relay endpoints currently connected to their relay.
    pub connected: usize,
    /// Whether the primary (address-publishing) endpoint is connected to its relay.
    pub primary_connected: bool,
}

/// Accepting an incoming attempt does not wait for its handshake; the runtime can
/// bound concurrent handshakes and apply an independent deadline to each one.
#[async_trait::async_trait]
pub trait RemoteEndpoint: Send + Sync + std::fmt::Debug {
    fn address(&self) -> PeerAddress;
    /// Local listeners only. Public port mappings cannot be rebound on restart.
    fn listening_sockets(&self) -> Vec<std::net::SocketAddr> {
        Vec::new()
    }
    /// Whether a phone on another network can reach this endpoint right now. `None` when
    /// it is not meant to be reached that way (same network only) or cannot tell.
    fn online(&self) -> Option<bool> {
        None
    }
    /// Per-relay health when the endpoint uses relays. `None` for local-only endpoints.
    fn relay_health(&self) -> Option<RelayHealth> {
        self.online().map(|up| RelayHealth {
            total: 1,
            connected: usize::from(up),
            primary_connected: up,
        })
    }
    /// Ask the underlying transport to re-probe network interfaces and relays without
    /// dropping active connections.
    async fn notify_network_change(&self) {}
    /// Lightweight hash of active non-loopback interface addresses, if available.
    fn network_fingerprint(&self) -> Option<u64> {
        None
    }
    async fn accept(&self) -> Result<Box<dyn RemoteHandshake>, TransportError>;
    async fn connect(
        &self,
        address: &PeerAddress,
    ) -> Result<Arc<dyn RemoteConnection>, TransportError>;
    async fn close(&self);
}

#[async_trait::async_trait]
pub trait RemoteHandshake: Send + std::fmt::Debug {
    async fn complete(self: Box<Self>) -> Result<Arc<dyn RemoteConnection>, TransportError>;
}

#[async_trait::async_trait]
pub trait RemoteConnection: Send + Sync + std::fmt::Debug {
    /// Identity from a completed handshake, never a client-supplied message field.
    fn peer(&self) -> DeviceId;
    async fn receive(&self) -> Result<IncomingRequest, TransportError>;
    /// Client-side operation used by reference clients and interoperability tests.
    async fn request(&self, request: &RemoteRequest) -> Result<RemoteResponse, TransportError>;
    /// Signal durable removal, distinct from ordinary shutdown and transient loss.
    fn revoke(&self);
    fn close(&self);
}

#[derive(Debug)]
pub struct IncomingRequest {
    pub request: RemoteRequest,
    pub reply: Box<dyn RemoteReply>,
}

#[async_trait::async_trait]
pub trait RemoteReply: Send + std::fmt::Debug {
    async fn send(self: Box<Self>, response: RemoteResponse) -> Result<(), TransportError>;
}
