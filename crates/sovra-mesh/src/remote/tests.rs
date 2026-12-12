use std::time::Duration;

use sovra_core::remote_control::{InvitationSecret, RemoteOperation};

use super::*;

#[tokio::test]
#[ignore = "requires Internet access to the public Iroh relays; run explicitly"]
async fn remote_protocol_crosses_a_public_relay_with_direct_networking_disabled() {
    tokio::time::timeout(Duration::from_secs(45), async {
        let desktop = RemoteMesh::bind([61; 32], Reach::Internet).await.unwrap();
        let phone = Endpoint::builder(presets::N0)
            .secret_key(SecretKey::from_bytes(&[62; 32]))
            .alpns(vec![REMOTE_ALPN.to_vec()])
            .clear_ip_transports()
            .bind()
            .await
            .unwrap();
        desktop.any_online().await;
        phone.online().await;
        assert_eq!(phone.bound_sockets(), [] as [SocketAddr; 0]);
        // What an older phone build does: dial only the relay named in the pairing code,
        // which is the first one this computer is connected to.
        let (server, raw) = tokio::join!(
            async { desktop.accept().await.unwrap().complete().await.unwrap() },
            phone.connect(Mesh::target(&desktop.address()).unwrap(), REMOTE_ALPN),
        );
        let raw = raw.unwrap();
        let client = connection(raw.clone()).unwrap();
        let request = RemoteRequest {
            version: 1,
            operation: RemoteOperation::Hello {},
        };
        let response = RemoteResponse::Result {
            value: serde_json::json!({"text": "relay".repeat(20_000)}),
        };
        let ((), actual) = tokio::join!(
            async {
                let incoming = server.receive().await.unwrap();
                assert_eq!(incoming.request, request);
                incoming.reply.send(response.clone()).await.unwrap();
            },
            client.request(&request),
        );
        assert_eq!(actual.unwrap(), response);
        assert!(raw.paths().iter().any(|path| path.is_relay()));
        assert!(!raw.paths().iter().any(|path| path.is_ip()));
        client.close();
        desktop.close().await;
        phone.close().await;
    })
    .await
    .expect("relay roundtrip within 45 seconds");
}

/// Staying connected: a phone that says nothing for 20 s (four times the old 5 s cutoff,
/// and past the point where idle UDP mappings and silent QUIC connections used to be
/// dropped) is still on the same connection afterwards, because this computer's
/// keep-alives hold it open. The phone sets no keep-alive of its own, like a build that
/// never did, so this proves the computer's side alone is enough.
#[tokio::test]
#[ignore = "requires Internet access to the public Iroh relays; run explicitly"]
async fn a_silent_phone_stays_connected_through_the_relay_on_the_computers_keep_alives() {
    tokio::time::timeout(Duration::from_secs(90), async {
        let desktop = RemoteMesh::bind([67; 32], Reach::Internet).await.unwrap();
        let phone = Endpoint::builder(presets::N0)
            .secret_key(SecretKey::from_bytes(&[68; 32]))
            .alpns(vec![REMOTE_ALPN.to_vec()])
            .clear_ip_transports()
            .bind()
            .await
            .unwrap();
        desktop.any_online().await;
        phone.online().await;
        let (server, raw) = tokio::join!(
            async { desktop.accept().await.unwrap().complete().await.unwrap() },
            phone.connect(Mesh::target(&desktop.address()).unwrap(), REMOTE_ALPN),
        );
        let raw = raw.unwrap();
        let client = connection(raw.clone()).unwrap();
        let request = RemoteRequest {
            version: 1,
            operation: RemoteOperation::Hello {},
        };
        let response = RemoteResponse::Result {
            value: serde_json::json!({"text": "still here"}),
        };
        for pause in [Duration::ZERO, Duration::from_secs(20)] {
            tokio::time::sleep(pause).await;
            assert!(
                raw.close_reason().is_none(),
                "the connection must survive {pause:?} of silence"
            );
            let ((), actual) = tokio::join!(
                async {
                    let incoming = server.receive().await.unwrap();
                    assert_eq!(incoming.request, request);
                    incoming.reply.send(response.clone()).await.unwrap();
                },
                client.request(&request),
            );
            assert_eq!(actual.unwrap(), response);
        }
        assert!(raw.paths().iter().any(|path| path.is_relay()));
        client.close();
        desktop.close().await;
        phone.close().await;
    })
    .await
    .expect("a silent phone keeps its connection");
}

/// The 4G failure: a phone whose network allows only some of n0's relays. Through each
/// public relay alone, with no direct sockets, the phone must still reach the computer.
/// A relay this computer's own network cannot reach is logged and skipped (run with
/// `--nocapture` to see which); at least one must carry the phone through.
#[tokio::test]
#[ignore = "requires Internet access to the public Iroh relays; run explicitly"]
async fn a_relay_only_phone_reaches_the_computer_through_each_public_relay() {
    let _ = tracing_subscriber::fmt()
        .with_test_writer()
        .with_env_filter("sovra_mesh=info")
        .try_init();
    let desktop = RemoteMesh::bind([65; 32], Reach::Internet).await.unwrap();
    let relays = iroh::defaults::prod::default_relay_map().urls::<Vec<RelayUrl>>();
    assert_eq!(desktop.endpoints.len(), relays.len());
    let mut reached = Vec::new();
    for (endpoint, relay) in desktop.endpoints.iter().zip(&relays) {
        if tokio::time::timeout(Duration::from_secs(15), endpoint.online())
            .await
            .is_err()
        {
            let status: Vec<String> = endpoint
                .home_relay_status()
                .get()
                .iter()
                .map(|status| format!("{:?}", status.last_error()))
                .collect();
            tracing::warn!(%relay, ?status, "this network does not reach the relay; skipped");
            continue;
        }
        let phone = Endpoint::builder(presets::N0)
            .relay_mode(RelayMode::Custom(RelayMap::from_iter([relay.clone()])))
            .clear_address_lookup()
            .secret_key(SecretKey::generate())
            .alpns(vec![REMOTE_ALPN.to_vec()])
            .clear_ip_transports()
            .bind()
            .await
            .unwrap();
        let only_this_relay = EndpointAddr::from_parts(
            desktop.primary().id(),
            [TransportAddr::Relay(relay.clone())],
        );
        let (server, raw) = tokio::time::timeout(Duration::from_secs(30), async {
            tokio::join!(
                async { desktop.accept().await.unwrap().complete().await.unwrap() },
                phone.connect(only_this_relay, REMOTE_ALPN),
            )
        })
        .await
        .unwrap_or_else(|_| panic!("no connection through {relay} within 30 s"));
        let raw = raw.unwrap_or_else(|error| panic!("through {relay}: {error}"));
        assert_eq!(server.peer(), DeviceId(*phone.id().as_bytes()));
        assert!(raw.paths().iter().any(|path| path.is_relay()), "{relay}");
        raw.close(0u32.into(), b"test finished");
        phone.close().await;
        tracing::info!(%relay, "a relay-only phone reached the computer through this relay");
        reached.push(relay.clone());
    }
    assert!(
        !reached.is_empty(),
        "no public relay reachable from this network"
    );
    desktop.close().await;
}

#[tokio::test]
#[ignore = "requires Internet access to the public Iroh relays; run explicitly"]
async fn a_fresh_internet_endpoint_puts_its_relay_in_the_pairing_address() {
    let desktop = RemoteMesh::bind([63; 32], Reach::Internet).await.unwrap();
    // What the runtime encodes into the QR immediately after bind.
    assert!(desktop.address().relay.is_some(), "{:?}", desktop.address());
    desktop.close().await;
}

#[tokio::test]
async fn a_pinned_relay_is_in_every_pairing_code_at_once() {
    // No network needed: the pinned relay is named before it connects.
    let relays = [
        "https://relay.example.org./",
        "https://relay-two.example.org./",
    ];
    let desktop = RemoteMesh::bind_pinned([64; 32], &relays).await.unwrap();
    assert_eq!(desktop.address().relay.as_deref(), Some(relays[0]));
    assert_eq!(desktop.endpoints.len(), 2);
    assert!(
        RemoteMesh::bind_pinned([64; 32], &[] as &[&str])
            .await
            .is_err()
    );
    desktop.close().await;
}

/// Every endpoint answers for the same key. A phone that arrives at a stand-in (here by its
/// LAN address, standing in for a relay only the phone's network allows) is accepted and
/// sees the same computer identity as the pairing code names.
#[tokio::test]
async fn a_phone_arriving_at_any_endpoint_is_accepted() {
    let relays = [
        "https://relay.example.org./",
        "https://relay-two.example.org./",
    ];
    let desktop = RemoteMesh::bind_pinned([67; 32], &relays).await.unwrap();
    let phone = RemoteMesh::bind([68; 32], Reach::LocalOnly).await.unwrap();
    let stand_in = &desktop.endpoints[1];
    assert_eq!(stand_in.id(), desktop.primary().id());
    let mut at_stand_in = peer_address(stand_in);
    at_stand_in.relay = None;
    assert_eq!(at_stand_in.device, desktop.address().device);
    assert_ne!(at_stand_in.addrs, desktop.address().addrs);
    let (server, client) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(
            async { desktop.accept().await.unwrap().complete().await.unwrap() },
            phone.connect(&at_stand_in),
        )
    })
    .await
    .unwrap();
    let client = client.unwrap();
    assert_eq!(server.peer(), phone.address().device);
    assert_eq!(client.peer(), desktop.address().device);
    client.close();
    desktop.close().await;
    phone.close().await;
}

/// Dialling adds every relay this mesh is on, once, after the code's own hints.
#[tokio::test]
async fn dialling_adds_every_relay_of_this_mesh_once() {
    let relays = [
        "https://relay.example.org./",
        "https://relay-two.example.org./",
    ];
    let desktop = RemoteMesh::bind_pinned([69; 32], &relays).await.unwrap();
    let address = PeerAddress {
        device: Mesh::device_for(&[70; 32]),
        relay: Some(relays[1].into()),
        addrs: vec!["192.168.0.2:4000".into()],
    };
    let target = desktop.target(&address).unwrap();
    assert_eq!(target.relay_urls().count(), 2);
    assert_eq!(target.ip_addrs().count(), 1);
    desktop.close().await;
}

async fn connected(
    desktop: &RemoteMesh,
    phone: &RemoteMesh,
) -> (Arc<dyn RemoteConnection>, Arc<dyn RemoteConnection>) {
    tokio::time::timeout(Duration::from_secs(10), async {
        let address = desktop.address();
        let (server, client) = tokio::join!(
            async { desktop.accept().await.unwrap().complete().await.unwrap() },
            phone.connect(&address),
        );
        (server, client.unwrap())
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn authenticated_phone_identity_and_multiple_bounded_exchanges() {
    let desktop = RemoteMesh::bind([31; 32], Reach::LocalOnly).await.unwrap();
    let phone = RemoteMesh::bind([32; 32], Reach::LocalOnly).await.unwrap();
    let (server, client) = connected(&desktop, &phone).await;
    assert_eq!(server.peer(), phone.address().device);
    assert_eq!(client.peer(), desktop.address().device);
    for operation in [
        RemoteOperation::Pair {
            secret: InvitationSecret([8; 32]),
            name: "My phone".into(),
        },
        RemoteOperation::Hello {},
    ] {
        let request = RemoteRequest {
            version: 1,
            operation,
        };
        let response = RemoteResponse::Result {
            value: serde_json::json!({"text": "x".repeat(100_000)}),
        };
        let actual = tokio::time::timeout(Duration::from_secs(10), async {
            let ((), actual) = tokio::join!(
                async {
                    let incoming = server.receive().await.unwrap();
                    assert_eq!(incoming.request, request);
                    incoming.reply.send(response.clone()).await.unwrap();
                },
                client.request(&request)
            );
            actual.unwrap()
        })
        .await
        .unwrap();
        assert_eq!(actual, response);
    }
    server.close();
    assert!(
        tokio::time::timeout(
            Duration::from_secs(5),
            client.request(&RemoteRequest {
                version: 1,
                operation: RemoteOperation::Hello {}
            })
        )
        .await
        .unwrap()
        .is_err()
    );
    desktop.close().await;
    phone.close().await;
}

/// A phone without a relay only knows `ip:port`, so access that restarts after
/// sleep must come back where it was.
#[tokio::test]
async fn a_reopened_endpoint_keeps_its_port() {
    // Outside the usual ephemeral range so another concurrently running test does
    // not immediately claim the port after the first endpoint closes.
    let port = (20_000_u16..=30_000)
        .find(|port| std::net::UdpSocket::bind(("0.0.0.0", *port)).is_ok())
        .expect("an available test port below the ephemeral range");
    let first = RemoteMesh::bind_on([39; 32], Reach::LocalOnly, Some(port))
        .await
        .unwrap();
    assert_eq!(first.port(), Some(port));
    first.close().await;
    drop(first);
    let again = RemoteMesh::bind_on([39; 32], Reach::LocalOnly, Some(port))
        .await
        .unwrap();
    assert_eq!(again.port(), Some(port));
    again.close().await;
}

#[tokio::test]
async fn a_port_taken_meanwhile_does_not_stop_phone_access() {
    let other = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let port = other.local_addr().unwrap().port();
    let mesh = RemoteMesh::bind_on([40; 32], Reach::LocalOnly, Some(port))
        .await
        .unwrap();
    assert!(mesh.port().is_some_and(|bound| bound != port));
    mesh.close().await;
}

#[tokio::test]
async fn wrong_protocol_never_becomes_a_remote_connection() {
    let desktop = RemoteMesh::bind([33; 32], Reach::LocalOnly).await.unwrap();
    let phone = RemoteMesh::bind([34; 32], Reach::LocalOnly).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        let (server, client) = tokio::join!(
            async { desktop.accept().await.unwrap().complete().await },
            phone
                .primary()
                .connect(Mesh::target(&desktop.address()).unwrap(), b"sovra/groups/1"),
        );
        assert!(server.is_err());
        assert!(client.is_err());
    })
    .await
    .unwrap();
    desktop.close().await;
    phone.close().await;
}

#[tokio::test]
async fn malformed_and_oversized_frames_never_reach_the_handler() {
    let desktop = RemoteMesh::bind([35; 32], Reach::LocalOnly).await.unwrap();
    let phone = RemoteMesh::bind([36; 32], Reach::LocalOnly).await.unwrap();
    for bytes in [b"not json".to_vec(), vec![b'x'; MAX_REQUEST_BYTES + 1]] {
        tokio::time::timeout(Duration::from_secs(10), async {
            let (server, raw) = tokio::join!(
                async { desktop.accept().await.unwrap().complete().await.unwrap() },
                phone
                    .primary()
                    .connect(Mesh::target(&desktop.address()).unwrap(), REMOTE_ALPN),
            );
            let raw = raw.unwrap();
            let (result, ()) = tokio::join!(server.receive(), async {
                let (mut send, mut recv) = raw.open_bi().await.unwrap();
                send.write_all(&bytes).await.unwrap();
                send.finish().unwrap();
                let response = recv.read_to_end(MAX_RESPONSE_BYTES).await;
                if bytes.len() <= MAX_REQUEST_BYTES {
                    assert!(matches!(
                        serde_json::from_slice::<RemoteResponse>(&response.unwrap()).unwrap(),
                        RemoteResponse::Error {
                            code: ErrorCode::InvalidRequest,
                            ..
                        }
                    ));
                }
            });
            assert!(result.is_err());
            raw.close(0u32.into(), b"test finished");
        })
        .await
        .unwrap();
    }
    desktop.close().await;
    phone.close().await;
}

#[tokio::test]
async fn changed_desktop_key_cannot_impersonate_a_saved_desktop() {
    let desktop = RemoteMesh::bind([37; 32], Reach::LocalOnly).await.unwrap();
    let phone = RemoteMesh::bind([38; 32], Reach::LocalOnly).await.unwrap();
    let mut address = desktop.address();
    address.device = Mesh::device_for(&[39; 32]);
    let attempt = tokio::time::timeout(Duration::from_secs(3), async {
        let (server, client) = tokio::join!(
            async { desktop.accept().await.unwrap().complete().await },
            phone.connect(&address),
        );
        assert!(server.is_err());
        client
    })
    .await;
    assert!(!matches!(attempt, Ok(Ok(_))));
    desktop.close().await;
    phone.close().await;
}

#[tokio::test]
async fn starting_with_no_relay_in_reach_stays_inside_its_allowance() {
    // Nothing listens on these: like a computer with no Internet, no relay ever connects.
    let relays: Vec<RelayUrl> = ["https://127.0.0.1:9", "https://127.0.0.1:11"]
        .iter()
        .map(|relay| relay.parse().unwrap())
        .collect();
    let allowance = Duration::from_millis(1500);
    let started = std::time::Instant::now();
    let mesh = RemoteMesh::on_relays_within([71; 32], relays, allowance, None)
        .await
        .unwrap();
    // Opening the endpoints comes out of the allowance; it is not added on top.
    assert!(
        started.elapsed() < allowance + Duration::from_millis(500),
        "took {:?}",
        started.elapsed()
    );
    assert_eq!(mesh.endpoints.len(), 2, "one endpoint per relay, in order");
    let address = mesh.address();
    assert_eq!(address.relay.as_deref(), Some("https://127.0.0.1:9/"));
    assert!(address.addrs.len() <= PairingTicket::MAX_ADDRS);
    mesh.close().await;
}

#[test]
fn the_packaged_relay_sets_only_limits_the_relay_enforces() {
    let config = include_str!("../../../../packaging/relay/relay.toml");
    let settings: Vec<&str> = config
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    assert!(settings.contains(&"[limits.client.rx]"));
    assert!(
        settings
            .iter()
            .any(|line| line.starts_with("bytes_per_second"))
    );
    // iroh-relay 1.4.1 reads these two and ignores them; setting them only misleads.
    assert!(!settings.iter().any(|line| line.starts_with("accept_conn_")));
}
