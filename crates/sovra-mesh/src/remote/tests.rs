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

/// A port that is still being let go is waited for, in both address families. One that
/// something else keeps does not stop phone access on the other.
#[tokio::test]
async fn a_rebind_waits_for_an_ipv6_port_that_is_still_being_let_go() {
    let secret = [92; 32];
    let Ok(held) = std::net::UdpSocket::bind("[::]:0") else {
        return; // This computer has no IPv6.
    };
    let port = held.local_addr().unwrap().port();
    let first = RemoteMesh::bind(secret, Reach::LocalOnly).await.unwrap();
    let mut saved = first.address();
    first.close().await;
    let free = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let other = free.local_addr().unwrap().port();
    drop(free);
    saved.addrs = [format!("[::1]:{port}"), format!("127.0.0.1:{other}")]
        .into_iter()
        .collect();
    let listens = |mesh: &RemoteMesh| {
        let sockets = mesh.primary().bound_sockets();
        sockets.iter().any(|socket| socket.port() == port)
    };

    let kept = RemoteMesh::bind_keeping(secret, Reach::LocalOnly, Some(&saved))
        .await
        .expect("the other family still opens");
    assert!(!listens(&kept), "something else holds that port");
    kept.close().await;
    drop(kept);

    let release = async {
        n0_future::time::sleep(Duration::from_millis(150)).await;
        drop(held);
    };
    let (restored, ()) = tokio::join!(
        RemoteMesh::bind_keeping(secret, Reach::LocalOnly, Some(&saved)),
        release
    );
    let restored = restored.unwrap();
    assert!(
        listens(&restored),
        "{:?}",
        restored.primary().bound_sockets()
    );
    restored.close().await;
}

/// The port a phone saved still accepts after the listener is closed and opened
/// again, under the same device key. A fresh bind, while that port is held, gets
/// a different one: preserving the port is the product path, not a frozen socket.
#[tokio::test]
async fn a_rebind_keeps_the_direct_address_a_phone_already_saved() {
    let secret = [91; 32];
    let first = RemoteMesh::bind(secret, Reach::LocalOnly).await.unwrap();
    let saved = first.address();
    assert_eq!(saved.device, Mesh::device_for(&secret));
    assert!(saved.relay.is_none(), "local reach names no relay");
    assert!(
        !saved.addrs.is_empty(),
        "a phone has a direct address to save"
    );
    first.close().await;
    drop(first);

    let restored = RemoteMesh::bind_keeping(secret, Reach::LocalOnly, Some(&saved))
        .await
        .unwrap();
    assert_eq!(restored.address().device, saved.device);
    let restored_ports: Vec<u16> = restored
        .primary()
        .bound_sockets()
        .into_iter()
        .map(|socket| socket.port())
        .collect();
    for addr in &saved.addrs {
        let socket: SocketAddr = addr.parse().expect("a published address is a socket");
        assert!(
            restored_ports.contains(&socket.port()),
            "rebinding did not keep port {} from {addr}; listening on {restored_ports:?}",
            socket.port()
        );
    }

    let phone = RemoteMesh::bind([92; 32], Reach::LocalOnly).await.unwrap();
    let dial = PeerAddress {
        relay: None,
        ..saved.clone()
    };
    let (server, client) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(
            async { restored.accept().await.unwrap().complete().await.unwrap() },
            phone.connect(&dial),
        )
    })
    .await
    .expect("the address saved before the rebind still connects");
    let client = client.expect("dial the saved address");
    assert_eq!(client.peer(), saved.device);
    assert_eq!(server.peer(), phone.address().device);

    let fresh = RemoteMesh::bind(secret, Reach::LocalOnly).await.unwrap();
    let fresh_ports: Vec<u16> = fresh
        .primary()
        .bound_sockets()
        .into_iter()
        .map(|socket| socket.port())
        .collect();
    assert!(
        fresh_ports
            .iter()
            .all(|port| !restored_ports.contains(port)),
        "a fresh bind reused {restored_ports:?}; got {fresh_ports:?}"
    );

    client.close();
    phone.close().await;
    restored.close().await;
    fresh.close().await;
}

/// iroh publishes the LAN socket and the port the router mapped. Both are IPv4.
/// Rebinding must still come up on the local port; the mapped port is not a second socket.
#[tokio::test]
async fn a_rebind_with_two_ipv4_ports_keeps_the_local_one() {
    let secret = [95; 32];
    let first = RemoteMesh::bind(secret, Reach::LocalOnly).await.unwrap();
    let mut saved = first.address();
    let local = saved
        .addrs
        .iter()
        .find(|addr| {
            addr.parse::<SocketAddr>()
                .is_ok_and(|socket| socket.is_ipv4() && is_local_bind(socket.ip()))
        })
        .cloned()
        .expect("a local IPv4 address");
    let local_port = local.parse::<SocketAddr>().unwrap().port();
    let mapped_port = if local_port == 9 { 10 } else { 9 };
    saved.addrs.push(format!("203.0.113.10:{mapped_port}"));
    let ipv4_ports: Vec<u16> = saved
        .addrs
        .iter()
        .filter_map(|addr| addr.parse::<SocketAddr>().ok())
        .filter(SocketAddr::is_ipv4)
        .map(|socket| socket.port())
        .collect();
    assert_eq!(
        ipv4_ports
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        2,
        "the saved address names two IPv4 ports"
    );
    first.close().await;
    drop(first);

    let restored = RemoteMesh::bind_keeping(secret, Reach::LocalOnly, Some(&saved))
        .await
        .expect("two IPv4 ports must not stop the listener coming back");
    let restored_ports: Vec<u16> = restored
        .primary()
        .bound_sockets()
        .into_iter()
        .map(|socket| socket.port())
        .collect();
    assert!(
        restored_ports.contains(&local_port),
        "local port {local_port} is not listening; bound {restored_ports:?}"
    );
    assert!(
        !restored_ports.contains(&mapped_port),
        "the mapped port was bound as a second socket: {restored_ports:?}"
    );

    let phone = RemoteMesh::bind([96; 32], Reach::LocalOnly).await.unwrap();
    let dial = PeerAddress {
        device: saved.device,
        relay: None,
        addrs: vec![local],
    };
    let (server, client) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(
            async { restored.accept().await.unwrap().complete().await.unwrap() },
            phone.connect(&dial),
        )
    })
    .await
    .expect("the local address still connects when a mapped port was also saved");
    let client = client.expect("dial the local address");
    assert_eq!(client.peer(), saved.device);
    client.close();
    phone.close().await;
    restored.close().await;
    drop(server);
}

/// A relay named in the address a phone saved is still one this computer answers
/// on, under the same device key, including a relay that was not in the pin list.
#[tokio::test]
async fn a_rebind_keeps_the_relay_a_phone_already_saved() {
    let secret = [93; 32];
    let relays = [
        "https://relay.example.org./",
        "https://relay-two.example.org./",
    ];
    let first = RemoteMesh::bind_pinned(secret, &relays).await.unwrap();
    let mut saved = first.address();
    assert_eq!(saved.device, Mesh::device_for(&secret));
    assert_eq!(saved.relay.as_deref(), Some(relays[0]));
    saved.relay = Some("https://phone-saved.example.org./".into());
    first.close().await;
    drop(first);

    let restored = RemoteMesh::bind_pinned_keeping(secret, &relays, Some(&saved))
        .await
        .unwrap();
    assert_eq!(restored.address().device, saved.device);
    assert!(
        restored
            .relays
            .iter()
            .any(|relay| relay.as_str() == "https://phone-saved.example.org./"),
        "the saved relay is not served: {:?}",
        restored.relays
    );
    // Before that relay connects, the address a new phone would see still names it:
    // it was put first so the saved hint is the one published.
    assert_eq!(
        restored.address().relay.as_deref(),
        Some("https://phone-saved.example.org./")
    );
    restored.close().await;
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

#[cfg(target_os = "macos")]
#[test]
fn phone_hints_keep_the_private_ipv6_route_only_on_a_listening_socket() {
    let direct: IpAddr = "fd09::1".parse().unwrap();
    let mut hints = vec!["192.168.1.1:5000".to_owned()];
    let sockets = [
        "0.0.0.0:5000".parse().unwrap(),
        "[::]:6000".parse().unwrap(),
    ];
    add_private_routes(
        &mut hints,
        &sockets,
        [
            direct,
            direct,
            "fe80::1".parse().unwrap(),
            "2001:db8::1".parse().unwrap(),
            "127.0.0.1".parse().unwrap(),
        ],
    );
    PairingTicket::fit_addresses(&mut hints);
    assert_eq!(hints, ["192.168.1.1:5000", "[fd09::1]:6000"]);
    let mut absent = Vec::new();
    add_private_routes(&mut absent, &sockets[..1], [direct]);
    add_private_routes(&mut absent, &["[::1]:6000".parse().unwrap()], [direct]);
    assert_eq!(absent, Vec::<String>::new());
}

#[test]
fn partial_relay_bind_keeps_successful_endpoints_aligned_with_relays() {
    let first: RelayUrl = "https://one.example.org./".parse().unwrap();
    let second: RelayUrl = "https://two.example.org./".parse().unwrap();
    let third: RelayUrl = "https://three.example.org./".parse().unwrap();
    let (endpoints, relays) = partition_bound_endpoints(
        vec![first.clone(), second.clone(), third.clone()],
        vec![
            Err(MeshError::Bind("blocked".into())),
            Ok("ep-two"),
            Err(MeshError::Bind("timeout".into())),
        ],
    )
    .expect("at least one endpoint succeeded");
    assert_eq!(endpoints, vec!["ep-two"]);
    assert_eq!(relays, vec![second]);

    let failed = partition_bound_endpoints::<&str>(
        vec![first, third],
        vec![
            Err(MeshError::Bind("first failed".into())),
            Err(MeshError::Bind("second failed".into())),
        ],
    );
    assert!(failed.is_err(), "fails only when every endpoint fails");
}

#[tokio::test]
async fn one_closed_endpoint_does_not_stop_accepting_on_the_others() {
    let relays = [
        "https://relay.example.org./",
        "https://relay-two.example.org./",
    ];
    let desktop = RemoteMesh::bind_pinned([73; 32], &relays).await.unwrap();
    let phone = RemoteMesh::bind([74; 32], Reach::LocalOnly).await.unwrap();
    let mut primary = peer_address(desktop.primary());
    primary.relay = None;

    // Close the stand-in endpoint; the primary must keep accepting phones.
    desktop.endpoints[1].close().await;
    let (server, client) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(
            async { desktop.accept().await.unwrap().complete().await.unwrap() },
            phone.connect(&primary),
        )
    })
    .await
    .expect("primary endpoint still accepts after stand-in closes");
    let client = client.unwrap();
    assert_eq!(server.peer(), phone.address().device);
    assert_eq!(client.peer(), desktop.address().device);

    // Calling notify_network_change must not drop an active connection.
    desktop.notify_network_change().await;
    let request = RemoteRequest {
        version: 1,
        operation: RemoteOperation::Hello {},
    };
    let response = RemoteResponse::Result {
        value: serde_json::json!({"ok": true}),
    };
    let ((), actual) = tokio::join!(
        async {
            let incoming = server.receive().await.unwrap();
            incoming.reply.send(response.clone()).await.unwrap();
        },
        client.request(&request),
    );
    assert_eq!(actual.unwrap(), response);

    client.close();
    phone.close().await;
    // Once every endpoint closes, accept returns Closed.
    desktop.endpoints[0].close().await;
    assert!(matches!(
        desktop.accept().await,
        Err(TransportError::Closed)
    ));
}

#[tokio::test]
async fn relay_health_and_network_fingerprint_report_expected_state() {
    let local = RemoteMesh::bind([75; 32], Reach::LocalOnly).await.unwrap();
    assert_eq!(local.relay_health(), None);
    assert!(local.network_fingerprint().is_some());
    local.close().await;

    let relays = ["https://127.0.0.1:9/", "https://127.0.0.1:11/"];
    let pinned = RemoteMesh::bind_pinned([76; 32], &relays).await.unwrap();
    assert_eq!(
        pinned.relay_health(),
        Some(RelayHealth {
            total: 2,
            connected: 0,
            primary_connected: false,
        })
    );
    assert_eq!(
        pinned.network_fingerprint(),
        pinned.network_fingerprint(),
        "stable while interfaces do not change"
    );
    pinned.close().await;
}
