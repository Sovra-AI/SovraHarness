use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use sovra_core::group::{
    GroupId, GroupRecord, GroupStore as _, OpHash, PeerHandler, PeerRequest, PeerResponse, Refusal,
    Spawn,
};

use super::*;

/// Answers every sync with an empty diff and counts calls; refuses pushes.
struct Recorder {
    seen_from: std::sync::Mutex<Vec<DeviceId>>,
    calls: AtomicUsize,
}

#[async_trait::async_trait]
impl PeerHandler for Recorder {
    async fn handle(&self, from: DeviceId, request: PeerRequest) -> PeerResponse {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.seen_from.lock().expect("not poisoned").push(from);
        match request {
            PeerRequest::Sync { membership, .. } => PeerResponse::Synced {
                membership: Vec::new(),
                knowledge: Vec::new(),
                want_membership: membership,
                want_knowledge: BTreeSet::new(),
            },
            PeerRequest::Join { .. }
            | PeerRequest::Push { .. }
            | PeerRequest::Ask { .. }
            | PeerRequest::JoinByCode { .. }
            | PeerRequest::ConfirmJoin { .. }
            | PeerRequest::Work { .. }
            | PeerRequest::WorkNext { .. }
            | PeerRequest::WorkCancel { .. }
            | PeerRequest::SyncCheck { .. }
            | PeerRequest::AuditSync { .. }
            | PeerRequest::Training { .. }
            | PeerRequest::Invites { .. }
            | PeerRequest::GetBlobChunk { .. }
            | PeerRequest::PakeStart { .. }
            | PeerRequest::PakeConfirm { .. }
            | PeerRequest::HeadDigest { .. } => PeerResponse::Refused {
                reason: Refusal::NotAMember,
            },
        }
    }
}

/// Owned tasks, as the runtime does it: everything lands in one `JoinSet`.
fn spawner() -> (Spawn, Arc<std::sync::Mutex<tokio::task::JoinSet<()>>>) {
    let tasks = Arc::new(std::sync::Mutex::new(tokio::task::JoinSet::new()));
    let owner = tasks.clone();
    let spawn: Spawn = Arc::new(move |task| {
        owner.lock().expect("not poisoned").spawn(task);
    });
    (spawn, tasks)
}

/// Serves `mesh` on an owned task until it is closed.
fn serve(mesh: &Mesh, handler: Arc<dyn PeerHandler>) -> tokio::task::JoinSet<()> {
    let (spawn, _connections) = spawner();
    let serving = mesh.clone();
    let mut server = tokio::task::JoinSet::new();
    server.spawn(async move { serving.serve(handler, spawn).await });
    server
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_computers_talk_directly_and_see_each_others_keys() {
    let a = Mesh::bind([1; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([2; 32], Reach::LocalOnly).await.expect("binds");
    assert_eq!(a.this_device(), Mesh::device_for(&[1; 32]));
    assert_ne!(a.this_device(), b.this_device());

    let recorder = Arc::new(Recorder {
        seen_from: std::sync::Mutex::new(Vec::new()),
        calls: AtomicUsize::new(0),
    });
    let mut server = serve(&b, recorder.clone());

    let wanted = BTreeSet::from([OpHash([7; 32])]);
    let request = PeerRequest::Sync {
        group: GroupId([9; 32]),
        membership: wanted.clone(),
        knowledge: BTreeSet::new(),
        from: a.address(),
    };
    let address = b.address();
    assert!(
        !address.addrs.is_empty(),
        "a local endpoint has direct addresses"
    );
    for _ in 0..2 {
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            a.request(&address, request.clone()),
        )
        .await
        .expect("answers in time")
        .expect("delivered");
        assert!(matches!(
            response,
            PeerResponse::Synced { ref want_membership, .. } if *want_membership == wanted
        ));
    }
    assert_eq!(recorder.calls.load(Ordering::SeqCst), 2);
    assert!(
        recorder
            .seen_from
            .lock()
            .expect("not poisoned")
            .iter()
            .all(|from| *from == a.this_device()),
        "the handler learns the caller's authenticated key"
    );

    b.close().await;
    a.close().await;
    while server.join_next().await.is_some() {}
    assert_eq!(
        a.request(&address, request).await,
        Err(TransportError::Closed)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_that_is_not_the_one_dialled_never_answers() {
    let a = Mesh::bind([3; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([4; 32], Reach::LocalOnly).await.expect("binds");
    let recorder = Arc::new(Recorder {
        seen_from: std::sync::Mutex::new(Vec::new()),
        calls: AtomicUsize::new(0),
    });
    let mut server = serve(&b, recorder);

    // Right addresses, wrong key: the QUIC handshake must fail.
    let mut impostor = b.address();
    impostor.device = Mesh::device_for(&[5; 32]);
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        a.request(
            &impostor,
            PeerRequest::Sync {
                group: GroupId([0; 32]),
                membership: BTreeSet::new(),
                knowledge: BTreeSet::new(),
                from: a.address(),
            },
        ),
    )
    .await;
    assert!(
        !matches!(result, Ok(Ok(_))),
        "must not reach a different key"
    );
    b.close().await;
    a.close().await;
    while server.join_next().await.is_some() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signatures_verify_only_for_the_signing_computer() {
    let a = Mesh::bind([6; 32], Reach::LocalOnly).await.expect("binds");
    let signature = a.sign(b"hello group");
    let verifier = a.verifier();
    assert!(verifier.verify(&a.this_device(), b"hello group", &signature));
    assert!(!verifier.verify(&a.this_device(), b"hello groups", &signature));
    assert!(!verifier.verify(&Mesh::device_for(&[7; 32]), b"hello group", &signature));
    a.close().await;
}

#[tokio::test]
async fn the_group_record_survives_a_save_and_reload() {
    let dir = std::env::temp_dir().join(format!(
        "sovra-mesh-store-{}-{}",
        std::process::id(),
        line!()
    ));
    let store = FileGroupStore::new(&dir);
    assert_eq!(store.load().await, Ok(GroupRecord::default()));
    let record = GroupRecord {
        person_name: "Mum".into(),
        computer_name: "Mum's laptop".into(),
        group: Some(GroupId([1; 32])),
        ..GroupRecord::default()
    };
    store.save(&record).await.expect("saves");
    assert_eq!(store.load().await, Ok(record));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(dir.join("group.json"))
            .expect("exists")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    std::fs::remove_dir_all(dir).expect("cleans up");
}

#[tokio::test]
async fn further_groups_each_get_a_file_of_their_own_that_goes_when_the_group_is_left() {
    use sovra_core::group::GroupStores as _;
    let dir = std::env::temp_dir().join(format!(
        "sovra-mesh-stores-{}-{}",
        std::process::id(),
        line!()
    ));
    let first = FileGroupStore::new(&dir);
    first
        .save(&GroupRecord {
            group: Some(GroupId([1; 32])),
            ..GroupRecord::default()
        })
        .await
        .expect("saves");
    std::fs::write(dir.join("group-notes.json"), b"{}").expect("writes");
    let stores = FileGroupStores::new(&dir);
    assert!(
        stores.existing().await.is_empty(),
        "the first group and stray files are not further groups"
    );

    let work = stores.fresh().expect("a new place");
    let club = stores.fresh().expect("another");
    for (store, id) in [(&work, 2), (&club, 3)] {
        store
            .save(&GroupRecord {
                group: Some(GroupId([id; 32])),
                ..GroupRecord::default()
            })
            .await
            .expect("saves");
    }
    let mut found = Vec::new();
    for store in FileGroupStores::new(&dir).existing().await {
        found.push(store.load().await.expect("loads").group);
    }
    found.sort();
    assert_eq!(found, [Some(GroupId([2; 32])), Some(GroupId([3; 32]))]);

    work.remove().await.expect("removes");
    work.remove().await.expect("removing twice is fine");
    assert_eq!(stores.existing().await.len(), 1);
    assert_eq!(
        first.load().await.expect("loads").group,
        Some(GroupId([1; 32]))
    );
    std::fs::remove_dir_all(dir).expect("cleans up");
}

struct XorGroupCipher(u8);

impl sovra_core::VaultCipher for XorGroupCipher {
    fn encrypt(
        &self,
        domain: &str,
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<Vec<u8>, sovra_core::VaultError> {
        let mut out = sovra_core::vault::SVE1_MAGIC.to_vec();
        let tag = domain
            .bytes()
            .chain(aad.iter().copied())
            .fold(self.0, |acc, b| acc.wrapping_add(b).rotate_left(1));
        out.push(tag);
        out.extend(plaintext.iter().map(|b| b ^ tag ^ self.0));
        Ok(out)
    }

    fn decrypt(
        &self,
        domain: &str,
        aad: &[u8],
        ciphertext: &[u8],
    ) -> Result<Vec<u8>, sovra_core::VaultError> {
        let rest = ciphertext
            .strip_prefix(sovra_core::vault::SVE1_MAGIC)
            .ok_or(sovra_core::VaultError::InvalidCiphertext)?;
        let (&tag, body) = rest
            .split_first()
            .ok_or(sovra_core::VaultError::InvalidCiphertext)?;
        let expected = domain
            .bytes()
            .chain(aad.iter().copied())
            .fold(self.0, |acc, b| acc.wrapping_add(b).rotate_left(1));
        if tag != expected {
            return Err(sovra_core::VaultError::InvalidCiphertext);
        }
        Ok(body.iter().map(|b| b ^ tag ^ self.0).collect())
    }
}

#[tokio::test]
async fn group_stores_encrypt_records_fail_closed_when_locked_and_migrate() {
    use sovra_core::group::GroupStores as _;
    let dir = std::env::temp_dir().join(format!(
        "sovra-mesh-vault-{}-{}",
        std::process::id(),
        line!()
    ));
    let vault = sovra_core::SharedVaultCipher::unlocked(Arc::new(XorGroupCipher(0x2F)));
    let first = FileGroupStore::new(&dir).with_vault(vault.clone());
    let stores = FileGroupStores::new(&dir).with_vault(vault.clone());

    let primary_record = GroupRecord {
        person_name: "Secret Primary Person".into(),
        computer_name: "Secret Laptop".into(),
        group: Some(GroupId([10; 32])),
        ..GroupRecord::default()
    };
    first.save(&primary_record).await.expect("saves primary");

    let extra = stores.fresh().expect("creates further store");
    let extra_record = GroupRecord {
        person_name: "Secret Secondary Person".into(),
        computer_name: "Secret Desktop".into(),
        group: Some(GroupId([20; 32])),
        ..GroupRecord::default()
    };
    extra.save(&extra_record).await.expect("saves extra");

    // Inspect all group*.json files on disk: must start with SVE1 and hide plaintext.
    let mut group_files = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("reads dir") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|e| e == "json") {
            let raw = std::fs::read(&path).expect("reads raw");
            assert!(
                sovra_core::vault::is_encrypted_blob(&raw),
                "{path:?} must be SVE1"
            );
            assert!(
                !raw.windows("Secret".len()).any(|w| w == b"Secret"),
                "{path:?} leaked plaintext"
            );
            group_files.push(path);
        }
    }
    assert_eq!(group_files.len(), 2);

    assert_eq!(first.load().await.expect("loads primary"), primary_record);
    let existing = stores.existing().await;
    assert_eq!(existing.len(), 1);
    assert_eq!(existing[0].load().await.expect("loads extra"), extra_record);

    // Locked vault fails closed.
    vault.lock();
    assert!(first.load().await.is_err());
    assert!(first.save(&primary_record).await.is_err());
    assert!(existing[0].load().await.is_err());
    assert!(stores.migrate_vault(false).is_err());
    // Plaintext store refuses encrypted files.
    assert!(FileGroupStore::new(&dir).load().await.is_err());

    // Unlock and migrate all group files back to plaintext.
    vault.unlock(Arc::new(XorGroupCipher(0x2F)));
    stores
        .migrate_vault(false)
        .expect("decrypt migration succeeds");
    for path in &group_files {
        assert!(
            !sovra_core::vault::is_encrypted_blob(&std::fs::read(path).unwrap()),
            "{path:?} should be plaintext"
        );
    }
    assert_eq!(
        FileGroupStore::new(&dir)
            .load()
            .await
            .expect("plain primary"),
        primary_record
    );
    let plain_existing = FileGroupStores::new(&dir).existing().await;
    assert_eq!(
        plain_existing[0].load().await.expect("plain extra"),
        extra_record
    );

    // Migrate forward to encrypted again (idempotent).
    stores
        .migrate_vault(true)
        .expect("encrypt migration succeeds");
    stores
        .migrate_vault(true)
        .expect("idempotent encrypt migration");
    for path in &group_files {
        assert!(
            sovra_core::vault::is_encrypted_blob(&std::fs::read(path).unwrap()),
            "{path:?} should be encrypted again"
        );
    }
    assert_eq!(first.load().await.expect("loads primary"), primary_record);
    assert_eq!(
        stores.existing().await[0]
            .load()
            .await
            .expect("loads extra"),
        extra_record
    );

    std::fs::remove_dir_all(dir).expect("cleans up");
}

/// Answers a sync with a full, budget-sized batch of shared artifacts.
struct BigLibrary(Vec<sovra_core::group::KnowledgeOp>);

#[async_trait::async_trait]
impl PeerHandler for BigLibrary {
    async fn handle(&self, _from: DeviceId, request: PeerRequest) -> PeerResponse {
        let PeerRequest::Sync {
            knowledge: known, ..
        } = request
        else {
            return PeerResponse::Refused {
                reason: Refusal::NotAMember,
            };
        };
        let (knowledge, _) = sovra_core::group::within_budget(
            self.0
                .iter()
                .filter(|op| !known.contains(&op.hash()))
                .cloned()
                .collect(),
            sovra_core::group::MAX_REPLY_KNOWLEDGE_BYTES,
        );
        PeerResponse::Synced {
            membership: Vec::new(),
            knowledge,
            want_membership: BTreeSet::new(),
            want_knowledge: BTreeSet::new(),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn notes_and_artifacts_cross_the_real_network_in_complete_signed_rounds() {
    use sovra_core::group::{KnowledgeBody, LaneId, UnsignedKnowledge};

    let a = Mesh::bind([5; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([6; 32], Reach::LocalOnly).await.expect("binds");
    let group = GroupId([9; 32]);
    // Lists with many line breaks, which JSON escapes, so the budget must count
    // encoded bytes rather than characters.
    let content = "- milk\n- \"eggs\"\n".repeat(30_000);
    assert!(content.len() <= sovra_core::group::MAX_SHARED_ARTIFACT_BYTES);
    let mut previous = None;
    let ops: Vec<_> = (1..=40_u64)
        .map(|seq| {
            let unsigned = UnsignedKnowledge {
                group,
                lane: LaneId::whole_group(&group),
                author: b.this_device(),
                seq,
                prev: previous,
                deps: previous.into_iter().collect(),
                at: sovra_core::Timestamp(i64::try_from(seq).expect("small")),
                membership_heads: Vec::new(),
                payload_hash: None,
                body: if seq % 2 == 0 {
                    KnowledgeBody::ShareArtifact {
                        title: format!("List {seq}"),
                        kind: sovra_core::artifacts::ArtifactKind::Checklist,
                        language: String::new(),
                        content: content.clone().into(),
                        replaces: Vec::new(),
                        origin: String::new(),
                    }
                } else {
                    KnowledgeBody::Share {
                        text: format!("Note {seq}: مرحباً 👋 café\nKeep every character."),
                        about: Vec::new(),
                        valid_at: None,
                        replaces: Vec::new(),
                    }
                },
            };
            let signature = b.sign(&unsigned.signing_bytes());
            let op = unsigned.sign(signature);
            previous = Some(op.hash());
            op
        })
        .collect();
    let mut server = serve(&b, Arc::new(BigLibrary(ops.clone())));

    let started = std::time::Instant::now();
    let mut received = Vec::new();
    let mut rounds = 0;
    while received.len() < ops.len() {
        assert!(rounds < ops.len(), "every round must make progress");
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            a.request(
                &b.address(),
                PeerRequest::Sync {
                    group,
                    membership: BTreeSet::new(),
                    knowledge: received
                        .iter()
                        .map(sovra_core::group::KnowledgeOp::hash)
                        .collect(),
                    from: a.address(),
                },
            ),
        )
        .await
        .expect("answers in time")
        .expect("budget-sized reply fits");
        let PeerResponse::Synced { knowledge, .. } = response else {
            panic!("expected a sync answer, got {response:?}");
        };
        assert!(!knowledge.is_empty(), "sync must make progress");
        if rounds == 0 {
            assert!(knowledge.len() < ops.len(), "exercise multiple rounds");
        }
        let verifier = a.verifier();
        assert!(knowledge.iter().all(|op| verifier.verify(
            &op.unsigned().author,
            &op.unsigned().signing_bytes(),
            op.signature()
        )));
        received.extend(knowledge);
        assert_eq!(
            received,
            ops[..received.len()],
            "exact signed content, oldest first"
        );
        rounds += 1;
    }
    tracing::info!(
        rounds,
        operations = received.len(),
        elapsed_ms = started.elapsed().as_millis(),
        "mixed group transfer verified"
    );

    b.close().await;
    a.close().await;
    while server.join_next().await.is_some() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_showing_a_code_is_found_on_the_same_network() {
    let showing = Mesh::bind([51; 32], Reach::LocalOnly).await.expect("binds");
    let typing = Mesh::bind([52; 32], Reach::LocalOnly).await.expect("binds");
    let bystander = Mesh::bind([53; 32], Reach::LocalOnly).await.expect("binds");
    // As in the app: the group service is running, and the code is shown first.
    let listening = Arc::new(Recorder {
        seen_from: std::sync::Mutex::new(Vec::new()),
        calls: AtomicUsize::new(0),
    });
    let mut server = serve(&typing, listening);
    showing.set_pairing_open(Some(5));
    bystander.set_pairing_open(Some(6));
    // The person reads the code aloud before the other presses Join: discovery has
    // already reported the computer by then, and must not need to report it again.
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;

    let mut found = Vec::new();
    for _ in 0..4 {
        found = typing.nearby_pairing(5, 3_000).await;
        if found
            .iter()
            .any(|peer| peer.device == showing.this_device())
        {
            break;
        }
    }
    assert!(
        typing.nearby.is_some() && showing.nearby.is_some(),
        "live test requires multicast"
    );
    let mine = found
        .iter()
        .find(|peer| peer.device == showing.this_device())
        .expect("the computer showing a code with this hint is found");
    assert!(!mine.addrs.is_empty(), "with an address to dial");
    assert!(
        found
            .iter()
            .all(|peer| peer.device != bystander.this_device()),
        "a computer showing a code with another hint is never contacted"
    );

    showing.close().await;
    typing.close().await;
    bystander.close().await;
    while server.join_next().await.is_some() {}
}

/// Collects broadcasts, for the gossip test.
#[derive(Default)]
struct Heard(std::sync::Mutex<Vec<Vec<u8>>>);

#[async_trait::async_trait]
impl sovra_core::group::GossipHandler for Heard {
    async fn received(&self, message: Vec<u8>) {
        self.0.lock().expect("not poisoned").push(message);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn group_members_hear_each_others_broadcasts_over_iroh_gossip() {
    let a = Mesh::bind([31; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([32; 32], Reach::LocalOnly).await.expect("binds");
    let quiet = Arc::new(Recorder {
        seen_from: std::sync::Mutex::new(Vec::new()),
        calls: AtomicUsize::new(0),
    });
    let mut a_server = serve(&a, quiet.clone());
    let mut b_server = serve(&b, quiet);
    let (spawn_a, _a_tasks) = spawner();
    let (spawn_b, _b_tasks) = spawner();
    let heard_by_a = Arc::new(Heard::default());
    let heard_by_b = Arc::new(Heard::default());
    let topic = [5; 32];
    a.gossip_join(topic, vec![b.address()], heard_by_a.clone(), spawn_a)
        .await;
    b.gossip_join(topic, vec![a.address()], heard_by_b.clone(), spawn_b)
        .await;
    // Broadcasts reach only current neighbours, so keep announcing until heard,
    // as the runtime does on every sync.
    let heard = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            a.gossip_send(topic, b"checkpoint from a".to_vec()).await;
            if heard_by_b
                .0
                .lock()
                .expect("not poisoned")
                .iter()
                .any(|m| m == b"checkpoint from a")
            {
                return;
            }
            n0_future::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    })
    .await;
    assert!(heard.is_ok(), "b heard a's broadcast");
    b.gossip_send(topic, b"cosigned by b".to_vec()).await;
    let back = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            if heard_by_a
                .0
                .lock()
                .expect("not poisoned")
                .iter()
                .any(|m| m == b"cosigned by b")
            {
                return;
            }
            n0_future::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(back.is_ok(), "a heard b's reply");
    // A computer never hears its own broadcast back.
    assert!(
        heard_by_a
            .0
            .lock()
            .expect("not poisoned")
            .iter()
            .all(|m| m != b"checkpoint from a")
    );
    a.close().await;
    b.close().await;
    while a_server.join_next().await.is_some() {}
    while b_server.join_next().await.is_some() {}
}

// ---- groups across the internet --------------------------------------------

/// Answers once `ready` is set; until then every answer is held back, like a
/// large document crawling through a relay.
struct Sleepy {
    ready: std::sync::atomic::AtomicBool,
}

#[async_trait::async_trait]
impl PeerHandler for Sleepy {
    async fn handle(&self, _from: DeviceId, _request: PeerRequest) -> PeerResponse {
        while !self.ready.load(Ordering::SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        PeerResponse::Accepted
    }
}

fn sync_request(mesh: &Mesh) -> PeerRequest {
    PeerRequest::Sync {
        group: GroupId([9; 32]),
        membership: BTreeSet::new(),
        knowledge: BTreeSet::new(),
        from: mesh.address(),
    }
}

fn pooled(mesh: &Mesh, device: &DeviceId) -> Option<usize> {
    mesh.pool
        .lock()
        .expect("not poisoned")
        .get(device)
        .map(|pooled| pooled.connection.stable_id())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn requests_reuse_one_connection_and_a_restarted_computer_is_dialled_again() {
    let a = Mesh::bind([21; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([22; 32], Reach::LocalOnly).await.expect("binds");
    assert_eq!(a.reachability(), Reachability::SameNetworkOnly);
    assert_eq!(a.route_to(&b.this_device()), None, "nothing open yet");
    let recorder = Arc::new(Recorder {
        seen_from: std::sync::Mutex::new(Vec::new()),
        calls: AtomicUsize::new(0),
    });
    let mut server = serve(&b, recorder.clone());

    a.request(&b.address(), sync_request(&a))
        .await
        .expect("delivered");
    let first = pooled(&a, &b.this_device()).expect("the connection is kept");
    a.request(&b.address(), sync_request(&a))
        .await
        .expect("delivered");
    assert_eq!(
        pooled(&a, &b.this_device()),
        Some(first),
        "the second request travels on the same connection"
    );
    assert_eq!(a.route_to(&b.this_device()), Some(Route::Direct));

    // The other computer is switched off and on again (same key, new port).
    b.close().await;
    while server.join_next().await.is_some() {}
    let b = Mesh::bind([22; 32], Reach::LocalOnly).await.expect("binds");
    let mut server = serve(&b, recorder.clone());
    tokio::time::timeout(
        std::time::Duration::from_secs(20),
        a.request(&b.address(), sync_request(&a)),
    )
    .await
    .expect("answers in time")
    .expect("a fresh connection replaces the dead one");
    assert_ne!(pooled(&a, &b.this_device()), Some(first));
    assert_eq!(recorder.calls.load(Ordering::SeqCst), 3);

    a.close().await;
    assert_eq!(
        pooled(&a, &b.this_device()),
        None,
        "closing empties the pool"
    );
    b.close().await;
    while server.join_next().await.is_some() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn giving_up_on_one_request_does_not_cut_off_another_on_the_same_connection() {
    let a = Mesh::bind([23; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([24; 32], Reach::LocalOnly).await.expect("binds");
    let sleepy = Arc::new(Sleepy {
        ready: std::sync::atomic::AtomicBool::new(false),
    });
    let mut server = serve(&b, sleepy.clone());
    let address = b.address();

    // A large document is on its way (here: an answer that takes its time).
    let mut slow = tokio::task::JoinSet::new();
    {
        let (a, address) = (a.clone(), address.clone());
        slow.spawn(async move { a.request(&address, sync_request(&a)).await });
    }
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while pooled(&a, &b.this_device()).is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the connection opens");
    let shared = pooled(&a, &b.this_device());

    // Beside it, a small question runs out of time and is dropped by the runtime.
    let gave_up = tokio::time::timeout(
        std::time::Duration::from_millis(300),
        a.request(&address, sync_request(&a)),
    )
    .await;
    assert!(gave_up.is_err(), "no answer came in time");
    assert_eq!(
        pooled(&a, &b.this_device()),
        shared,
        "the connection the document is travelling on stays open"
    );

    // The document still arrives, on that same connection.
    sleepy.ready.store(true, Ordering::SeqCst);
    let response = tokio::time::timeout(std::time::Duration::from_secs(20), slow.join_next())
        .await
        .expect("answers in time")
        .expect("the request was started")
        .expect("task finishes")
        .expect("the first request was not cut off");
    assert_eq!(response, PeerResponse::Accepted);
    assert_eq!(pooled(&a, &b.this_device()), shared);

    a.close().await;
    b.close().await;
    while server.join_next().await.is_some() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lone_request_that_is_given_up_on_does_not_leave_a_stuck_connection() {
    let a = Mesh::bind([25; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([26; 32], Reach::LocalOnly).await.expect("binds");
    let sleepy = Arc::new(Sleepy {
        ready: std::sync::atomic::AtomicBool::new(false),
    });
    let mut server = serve(&b, sleepy.clone());

    // Nothing else is on the connection when the runtime stops waiting: it may
    // have gone quiet (the other computer restarted), so it is not kept.
    let gave_up = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        a.request(&b.address(), sync_request(&a)),
    )
    .await;
    assert!(gave_up.is_err(), "no answer came");
    assert_eq!(pooled(&a, &b.this_device()), None);

    sleepy.ready.store(true, Ordering::SeqCst);
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        a.request(&b.address(), sync_request(&a)),
    )
    .await
    .expect("answers in time")
    .expect("delivered on a new connection");
    assert_eq!(response, PeerResponse::Accepted);

    a.close().await;
    b.close().await;
    while server.join_next().await.is_some() {}
}

/// A served computer whose every task can be stopped at once.
struct Running {
    mesh: Mesh,
    server: tokio::task::JoinSet<()>,
    connections: Arc<std::sync::Mutex<tokio::task::JoinSet<()>>>,
}

impl Running {
    fn start(mesh: Mesh, handler: Arc<dyn PeerHandler>) -> Self {
        let (spawn, connections) = spawner();
        let serving = mesh.clone();
        let mut server = tokio::task::JoinSet::new();
        server.spawn(async move { serving.serve(handler, spawn).await });
        Self {
            mesh,
            server,
            connections,
        }
    }

    /// Stops the computer with no goodbye: nothing is closed, no last packet is
    /// sent, as when the power goes or the lid shuts.
    async fn cut_off(mut self) {
        self.server.abort_all();
        while self.server.join_next().await.is_some() {}
        let mut connections = std::mem::take(&mut *self.connections.lock().expect("not poisoned"));
        connections.abort_all();
        while connections.join_next().await.is_some() {}
        drop(self.mesh);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_that_restarts_without_saying_goodbye_is_reached_again_at_once() {
    let a = Mesh::bind([27; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([28; 32], Reach::LocalOnly).await.expect("binds");
    let recorder = || {
        Arc::new(Recorder {
            seen_from: std::sync::Mutex::new(Vec::new()),
            calls: AtomicUsize::new(0),
        })
    };
    let mut a_server = serve(&a, recorder());
    let (b_device, b_address) = (b.this_device(), b.address());
    let running = Running::start(b.clone(), recorder());
    // Both ways, as two group computers that catch up with each other do.
    a.request(&b_address, sync_request(&a))
        .await
        .expect("delivered");
    b.request(&a.address(), sync_request(&b))
        .await
        .expect("delivered");
    let old = pooled(&a, &b_device).expect("kept");

    // B is cut off with no goodbye: no close reaches A, whose connection to it
    // goes on looking open.
    drop(b);
    running.cut_off().await;

    // B starts again and says hello, as a computer's first catch-up does.
    let b = Mesh::bind([28; 32], Reach::LocalOnly).await.expect("binds");
    let mut b_server = serve(&b, recorder());
    tokio::time::timeout(
        std::time::Duration::from_secs(20),
        b.request(&a.address(), sync_request(&b)),
    )
    .await
    .expect("answers in time")
    .expect("the restarted computer reaches A");

    // A's next request reaches the new B without waiting out the old connection.
    let started = std::time::Instant::now();
    // The old connection would take about thirty seconds to time out by itself.
    tokio::time::timeout(
        std::time::Duration::from_secs(15),
        a.request(&b.address(), sync_request(&a)),
    )
    .await
    .expect("no waiting for the old connection to time out")
    .expect("delivered to the restarted computer");
    assert_ne!(pooled(&a, &b.this_device()), Some(old));
    assert!(started.elapsed() < std::time::Duration::from_secs(15));

    a.close().await;
    b.close().await;
    while a_server.join_next().await.is_some() {}
    while b_server.join_next().await.is_some() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_already_waiting_on_a_computer_that_restarted_is_sent_again() {
    let a = Mesh::bind([29; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([30; 32], Reach::LocalOnly).await.expect("binds");
    let recorder = || {
        Arc::new(Recorder {
            seen_from: std::sync::Mutex::new(Vec::new()),
            calls: AtomicUsize::new(0),
        })
    };
    let mut a_server = serve(&a, recorder());
    // The first B never answers, like one that froze just before it was cut off.
    let b_device = b.this_device();
    let running = Running::start(
        b.clone(),
        Arc::new(Sleepy {
            ready: std::sync::atomic::AtomicBool::new(false),
        }),
    );
    b.request(&a.address(), sync_request(&b))
        .await
        .expect("delivered");
    let mut waiting = tokio::task::JoinSet::new();
    {
        let (a, address) = (a.clone(), b.address());
        waiting.spawn(async move { a.request(&address, sync_request(&a)).await });
    }
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while pooled(&a, &b_device).is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the request is on its way");
    // The connection has been in use for a while when B is cut off.
    tokio::time::sleep(SETTLED_AFTER + std::time::Duration::from_millis(200)).await;

    drop(b);
    running.cut_off().await;
    let b = Mesh::bind([30; 32], Reach::LocalOnly).await.expect("binds");
    let mut b_server = serve(&b, recorder());
    b.request(&a.address(), sync_request(&b))
        .await
        .expect("the restarted computer reaches A");

    // The waiting request is answered by the new B, long before the old
    // connection would have timed out.
    let response = tokio::time::timeout(std::time::Duration::from_secs(20), waiting.join_next())
        .await
        .expect("not left waiting for a computer that is gone")
        .expect("the request was started")
        .expect("task finishes")
        .expect("sent again and answered");
    assert!(matches!(response, PeerResponse::Synced { .. }));

    a.close().await;
    b.close().await;
    while a_server.join_next().await.is_some() {}
    while b_server.join_next().await.is_some() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restarted_computer_is_answered_on_its_new_connection_despite_old_broadcast_links() {
    let a = Mesh::bind([33; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([34; 32], Reach::LocalOnly).await.expect("binds");
    let recorder = || {
        Arc::new(Recorder {
            seen_from: std::sync::Mutex::new(Vec::new()),
            calls: AtomicUsize::new(0),
        })
    };
    let mut a_server = serve(&a, recorder());
    let old_address = b.address();
    let running = Running::start(b.clone(), recorder());
    // The broadcast layer keeps connections of its own between the two, which
    // nothing here can close when B vanishes.
    let (spawn_a, _a_tasks) = spawner();
    let spawn_b: Spawn = {
        let tasks = running.connections.clone();
        Arc::new(move |task| {
            tasks.lock().expect("not poisoned").spawn(task);
        })
    };
    let topic = [6; 32];
    let heard_by_b = Arc::new(Heard::default());
    a.gossip_join(
        topic,
        vec![old_address.clone()],
        Arc::new(Heard::default()),
        spawn_a,
    )
    .await;
    b.gossip_join(topic, vec![a.address()], heard_by_b.clone(), spawn_b)
        .await;
    a.request(&old_address, sync_request(&a))
        .await
        .expect("delivered");
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while heard_by_b.0.lock().expect("not poisoned").is_empty() {
            a.gossip_send(topic, b"hello".to_vec()).await;
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("the broadcast link is up");

    drop(b);
    running.cut_off().await;
    let b = Mesh::bind([34; 32], Reach::LocalOnly).await.expect("binds");
    let mut b_server = serve(&b, recorder());
    b.request(&a.address(), sync_request(&b))
        .await
        .expect("the restarted computer reaches A");

    // Dialling B now would hang for half a minute behind the dead broadcast
    // link. A answers on the connection B just opened instead.
    tokio::time::timeout(
        std::time::Duration::from_secs(8),
        a.request(&old_address, sync_request(&a)),
    )
    .await
    .expect("no waiting behind the old broadcast link")
    .expect("delivered to the restarted computer");

    a.close().await;
    b.close().await;
    while a_server.join_next().await.is_some() {}
    while b_server.join_next().await.is_some() {}
}

fn random_key() -> [u8; 32] {
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).expect("the OS has randomness");
    key
}

/// Two computers that can never connect directly: every packet crosses n0's relays
/// on the real internet, as between two homes whose routers block everything else.
/// Run with `cargo test -p sovra-mesh far_apart -- --ignored`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the internet: talks through n0's public relays"]
async fn two_computers_far_apart_reach_each_other_through_a_relay() {
    const ONLINE_MS: u64 = 20_000;
    let a = Mesh::bind(random_key(), Reach::RelayOnly)
        .await
        .expect("binds");
    let b = Mesh::bind(random_key(), Reach::RelayOnly)
        .await
        .expect("binds");
    a.wait_until_reachable(ONLINE_MS).await;
    b.wait_until_reachable(ONLINE_MS).await;
    assert_eq!(a.reachability(), Reachability::Anywhere);
    assert_eq!(b.reachability(), Reachability::Anywhere);
    let recorder = Arc::new(Recorder {
        seen_from: std::sync::Mutex::new(Vec::new()),
        calls: AtomicUsize::new(0),
    });
    let mut server = serve(&b, recorder.clone());

    // As an invite link carries it: the key and the relay, no usable direct address.
    let address = b.address();
    assert!(
        address.relay.is_some(),
        "a reachable computer names its relay"
    );
    assert!(
        address.addrs.is_empty(),
        "a relay-only computer offers no direct address"
    );
    let started = std::time::Instant::now();
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        a.request(&address, sync_request(&a)),
    )
    .await
    .expect("answers in time")
    .expect("delivered through the relay");
    let first = started.elapsed();
    assert_eq!(a.route_to(&b.this_device()), Some(Route::Relayed));
    let started = std::time::Instant::now();
    a.request(&address, sync_request(&a))
        .await
        .expect("delivered again");
    tracing::info!(?first, again = ?started.elapsed(), "relayed round trips");

    // As a saved group member is dialled after its relay changed: by key alone.
    let c = Mesh::bind(random_key(), Reach::RelayOnly)
        .await
        .expect("binds");
    c.wait_until_reachable(ONLINE_MS).await;
    let by_key = PeerAddress {
        device: b.this_device(),
        relay: None,
        addrs: Vec::new(),
    };
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        c.request(&by_key, sync_request(&c)),
    )
    .await
    .expect("answers in time")
    .expect("found by key and delivered through the relay");
    assert_eq!(recorder.calls.load(Ordering::SeqCst), 3);

    a.close().await;
    c.close().await;
    b.close().await;
    while server.join_next().await.is_some() {}
}

// ---- deflated frames, and computers on an older Sovra ------------------------

/// A sealed document as it travels: bytes written as hex inside JSON.
fn big_question(len: usize) -> PeerRequest {
    let mut bytes = vec![0u8; len / 2];
    getrandom::fill(&mut bytes).expect("the OS has randomness");
    PeerRequest::Ask {
        group: GroupId([9; 32]),
        question: serde_json::to_string(&Bytes::from(bytes)).expect("encodes"),
    }
}

#[test]
fn a_deflated_frame_is_about_half_the_size_and_is_never_unpacked_past_the_limit() {
    use std::io::Write as _;
    let request = big_question(400_000);
    let plain = frame(&request, false);
    let packed = frame(&request, true);
    assert!(
        packed.len() * 10 < plain.len() * 6,
        "hex deflates to nearly the bytes it stands for: {} of {}",
        packed.len(),
        plain.len()
    );
    assert_eq!(unframe::<PeerRequest>(&packed, true), Ok(request.clone()));
    assert_eq!(unframe::<PeerRequest>(&plain, false), Ok(request));
    assert!(matches!(
        unframe::<PeerRequest>(b"not deflate at all", true),
        Err(TransportError::Protocol(_))
    ));

    // A few kilobytes on the wire that would unpack to far more than one message.
    let mut packer = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    packer
        .write_all(&vec![b' '; MAX_PEER_MESSAGE_BYTES * 4])
        .expect("writes to memory");
    let bomb = packer.finish().expect("finishes");
    assert!(bomb.len() < 200_000);
    assert_eq!(
        unframe::<PeerRequest>(&bomb, true),
        Err(TransportError::Protocol("message too large".into()))
    );
}

/// A bare endpoint that speaks only the first protocol name, as Sovra 0.8 does.
async fn older_sovra(key: u8) -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::from_bytes(&[key; 32]))
        .alpns(vec![PEER_ALPN.to_vec()])
        .bind()
        .await
        .expect("binds")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn computers_on_this_sovra_deflate_and_still_talk_to_an_older_one_both_ways() {
    let new = Mesh::bind([31; 32], Reach::LocalOnly).await.expect("binds");
    let other = Mesh::bind([32; 32], Reach::LocalOnly).await.expect("binds");
    let recorder = Arc::new(Recorder {
        seen_from: std::sync::Mutex::new(Vec::new()),
        calls: AtomicUsize::new(0),
    });
    let mut server = serve(&other, recorder.clone());
    new.request(&other.address(), sync_request(&new))
        .await
        .expect("delivered");
    let negotiated = new
        .pool
        .lock()
        .expect("not poisoned")
        .get(&other.this_device())
        .map(|pooled| pooled.connection.alpn().to_vec());
    assert_eq!(negotiated.as_deref(), Some(PEER_ALPN_V3));

    // A v2 (deflate-only) computer calls this one: deflated JSON in, deflated JSON back.
    let v2 = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::from_bytes(&[34; 32]))
        .alpns(vec![PEER_ALPN_DEFLATE.to_vec()])
        .bind()
        .await
        .expect("binds");
    let v2_conn = v2
        .connect(
            Mesh::target(&other.address()).expect("valid"),
            PEER_ALPN_DEFLATE,
        )
        .await
        .expect("a v2 computer still connects");
    let (mut v2_send, mut v2_recv) = v2_conn.open_bi().await.expect("opens");
    v2_send
        .write_all(&frame(&sync_request(&new), true))
        .await
        .expect("writes");
    v2_send.finish().expect("finishes");
    let v2_reply = v2_recv
        .read_to_end(MAX_PEER_MESSAGE_BYTES)
        .await
        .expect("reads");
    assert!(matches!(
        unframe::<PeerResponse>(&v2_reply, true),
        Ok(PeerResponse::Synced { .. })
    ));
    v2_conn.close(0u32.into(), b"done");
    v2.close().await;

    // An older computer calls this one: plain JSON in, plain JSON back.
    let old = older_sovra(33).await;
    let connection = old
        .connect(Mesh::target(&other.address()).expect("valid"), PEER_ALPN)
        .await
        .expect("an older computer still connects");
    let (mut send, mut recv) = connection.open_bi().await.expect("opens");
    send.write_all(&encode(&sync_request(&new)))
        .await
        .expect("writes");
    send.finish().expect("finishes");
    let reply = recv
        .read_to_end(MAX_PEER_MESSAGE_BYTES)
        .await
        .expect("reads");
    assert!(matches!(
        decode::<PeerResponse>(&reply),
        Ok(PeerResponse::Synced { .. })
    ));
    connection.close(0u32.into(), b"done");

    // This computer calls an older one: it falls back to plain JSON.
    let answering = old.clone();
    let mut old_server = tokio::task::JoinSet::new();
    old_server.spawn(async move {
        let connection = answering
            .accept()
            .await
            .expect("a caller")
            .await
            .expect("handshake");
        let (mut send, mut recv) = connection.accept_bi().await.expect("a request");
        let bytes = recv
            .read_to_end(MAX_PEER_MESSAGE_BYTES)
            .await
            .expect("reads");
        assert!(decode::<PeerRequest>(&bytes).is_ok(), "plain JSON arrived");
        send.write_all(&encode(&PeerResponse::Accepted))
            .await
            .expect("writes");
        send.finish().expect("finishes");
        connection.closed().await;
    });
    let response = new
        .request(&peer_address(&old), sync_request(&new))
        .await
        .expect("delivered to the older computer");
    assert_eq!(response, PeerResponse::Accepted);

    new.close().await;
    other.close().await;
    old.close().await;
    while server.join_next().await.is_some() {}
    while old_server.join_next().await.is_some() {}
}

// ---- one connection, both ways; strangers kept within limits ----------------

/// Like [`Sleepy`], and counts how many requests reached it.
struct Held {
    ready: std::sync::atomic::AtomicBool,
    calls: AtomicUsize,
}

impl Held {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            ready: std::sync::atomic::AtomicBool::new(false),
            calls: AtomicUsize::new(0),
        })
    }

    async fn reached(&self, calls: usize) {
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            while self.calls.load(Ordering::SeqCst) < calls {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the requests arrive");
    }
}

#[async_trait::async_trait]
impl PeerHandler for Held {
    async fn handle(&self, _from: DeviceId, _request: PeerRequest) -> PeerResponse {
        self.calls.fetch_add(1, Ordering::SeqCst);
        while !self.ready.load(Ordering::SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        PeerResponse::Accepted
    }
}

fn recorder() -> Arc<Recorder> {
    Arc::new(Recorder {
        seen_from: std::sync::Mutex::new(Vec::new()),
        calls: AtomicUsize::new(0),
    })
}

/// A computer with tighter limits than the standard ones.
async fn bind_with(key: u8, limits: Limits) -> Mesh {
    let mut mesh = Mesh::bind([key; 32], Reach::LocalOnly)
        .await
        .expect("binds");
    mesh.intake = Arc::new(Intake {
        limits,
        ..Intake::default()
    });
    mesh
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn giving_up_on_a_request_does_not_cut_off_what_the_other_computer_is_sending() {
    let a = Mesh::bind([41; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([42; 32], Reach::LocalOnly).await.expect("binds");
    let a_handler = Held::new();
    let mut a_server = serve(&a, a_handler.clone());
    // B never answers, like a link too busy for a small question.
    let mut b_server = serve(&b, Held::new());

    // B is sending A a large document (here: A takes its time over it).
    let mut slow = tokio::task::JoinSet::new();
    {
        let (b, address) = (b.clone(), a.address());
        slow.spawn(async move { b.request(&address, sync_request(&b)).await });
    }
    a_handler.reached(1).await;
    let shared = pooled(&b, &a.this_device());
    assert!(shared.is_some());
    assert!(
        pooled(&a, &b.this_device()).is_some(),
        "A sends its own requests on the connection B opened"
    );

    // On that same connection A asks B something small, and gives up.
    let gave_up = tokio::time::timeout(
        std::time::Duration::from_millis(300),
        a.request(&b.address(), sync_request(&a)),
    )
    .await;
    assert!(gave_up.is_err(), "no answer came in time");

    // B's document still arrives: it was not cut off and sent again.
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    a_handler.ready.store(true, Ordering::SeqCst);
    let response = tokio::time::timeout(std::time::Duration::from_secs(20), slow.join_next())
        .await
        .expect("answers in time")
        .expect("the request was started")
        .expect("task finishes")
        .expect("B's request was not cut off");
    assert_eq!(response, PeerResponse::Accepted);
    assert_eq!(
        a_handler.calls.load(Ordering::SeqCst),
        1,
        "the document was sent once, not again on a new connection"
    );
    assert_eq!(pooled(&b, &a.this_device()), shared);

    a.close().await;
    b.close().await;
    while a_server.join_next().await.is_some() {}
    while b_server.join_next().await.is_some() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn many_requests_at_once_share_one_connection_that_is_forgotten_when_it_closes() {
    let a = Mesh::bind([43; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([44; 32], Reach::LocalOnly).await.expect("binds");
    let mut a_server = serve(&a, recorder());
    let mut b_server = serve(&b, recorder());

    // As at startup: catching up, presence and the rest all go out together.
    let mut requests = tokio::task::JoinSet::new();
    for _ in 0..10 {
        let (a, address) = (a.clone(), b.address());
        requests.spawn(async move { a.request(&address, sync_request(&a)).await });
    }
    while let Some(answer) = requests.join_next().await {
        answer.expect("task finishes").expect("delivered");
    }
    assert_eq!(
        b.intake.incoming.load(Ordering::SeqCst),
        1,
        "ten requests opened one connection, not ten"
    );
    assert_eq!(a.pool.lock().expect("not poisoned").len(), 1);
    assert_eq!(b.pool.lock().expect("not poisoned").len(), 1);
    assert!(a.dials.lock().expect("not poisoned").is_empty());

    // B goes away: A forgets the connection without having to ask again.
    b.close().await;
    while b_server.join_next().await.is_some() {}
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while pooled(&a, &b.this_device()).is_some() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("a closed connection leaves the pool");

    a.close().await;
    while a_server.join_next().await.is_some() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_that_only_called_in_is_forgotten_when_it_goes() {
    let a = Mesh::bind([45; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([46; 32], Reach::LocalOnly).await.expect("binds");
    let mut b_server = serve(&b, recorder());
    a.request(&b.address(), sync_request(&a))
        .await
        .expect("delivered");
    assert!(pooled(&b, &a.this_device()).is_some());

    a.close().await;
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while !b.pool.lock().expect("not poisoned").is_empty()
            || b.intake.incoming.load(Ordering::SeqCst) != 0
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("nothing of the caller is kept");

    b.close().await;
    while b_server.join_next().await.is_some() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn everyone_waiting_on_a_dial_that_fails_hears_so_without_dialling_again() {
    let a = Mesh::bind([47; 32], Reach::LocalOnly).await.expect("binds");
    let device = Mesh::device_for(&[48; 32]);
    let Ok(Err(mut dialling)) = a.dial_turn(device).await else {
        panic!("nobody else is dialling, so the turn is this one's");
    };
    let mut waiting = tokio::task::JoinSet::new();
    for _ in 0..3 {
        let a = a.clone();
        waiting.spawn(async move { a.dial_turn(device).await.map(|turn| turn.is_ok()) });
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(waiting.try_join_next().is_none(), "they wait for the dial");

    let unreachable = TransportError::Unreachable("nobody there".into());
    dialling.failed = Some(unreachable.clone());
    drop(dialling);
    while let Some(heard) =
        tokio::time::timeout(std::time::Duration::from_secs(20), waiting.join_next())
            .await
            .expect("woken when the dial ends")
    {
        assert_eq!(heard.expect("task finishes"), Err(unreachable.clone()));
    }
    assert!(a.dials.lock().expect("not poisoned").is_empty());

    // A dial that was given up on (not failed) hands its turn to the next in line.
    let Ok(Err(dialling)) = a.dial_turn(device).await else {
        panic!("the turn is free again");
    };
    let mut next = tokio::task::JoinSet::new();
    {
        let a = a.clone();
        next.spawn(async move { matches!(a.dial_turn(device).await, Ok(Err(_))) });
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    drop(dialling);
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(20), next.join_next())
            .await
            .expect("woken")
            .expect("the wait was started")
            .expect("task finishes"),
        "the one waiting dials next"
    );
    a.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_that_never_finishes_arriving_is_dropped() {
    let b = bind_with(
        49,
        Limits {
            read_base: std::time::Duration::from_millis(300),
            read_per_mib: std::time::Duration::ZERO,
            ..Limits::default()
        },
    )
    .await;
    let handler = recorder();
    let mut server = serve(&b, handler.clone());

    // Anyone with this computer's key can connect and start a request.
    let stranger = older_sovra(50).await;
    let connection = stranger
        .connect(Mesh::target(&b.address()).expect("valid"), PEER_ALPN)
        .await
        .expect("connects");
    let (mut send, _recv) = connection.open_bi().await.expect("opens");
    send.write_all(b"{\"never finished").await.expect("writes");
    let stopped = tokio::time::timeout(std::time::Duration::from_secs(20), send.stopped())
        .await
        .expect("the stream is let go of, not held open for good");
    assert!(matches!(stopped, Ok(Some(_))), "{stopped:?}");
    assert_eq!(handler.calls.load(Ordering::SeqCst), 0);
    assert_eq!(b.intake.reading.load(Ordering::SeqCst), 0);

    connection.close(0u32.into(), b"done");
    stranger.close().await;
    b.close().await;
    while server.join_next().await.is_some() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_connection_carries_sixteen_requests_at_once_and_the_rest_wait() {
    let a = Mesh::bind([51; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([52; 32], Reach::LocalOnly).await.expect("binds");
    let handler = Held::new();
    let mut server = serve(&b, handler.clone());

    let mut requests = tokio::task::JoinSet::new();
    for _ in 0..20 {
        let (a, address) = (a.clone(), b.address());
        requests.spawn(async move { a.request(&address, sync_request(&a)).await });
    }
    handler.reached(16).await;
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!(
        handler.calls.load(Ordering::SeqCst),
        16,
        "no more than sixteen are open at once"
    );

    // Nothing was refused: the rest go through as the first ones finish.
    handler.ready.store(true, Ordering::SeqCst);
    while let Some(answer) =
        tokio::time::timeout(std::time::Duration::from_secs(20), requests.join_next())
            .await
            .expect("answers in time")
    {
        assert_eq!(answer.expect("task finishes"), Ok(PeerResponse::Accepted));
    }
    assert_eq!(handler.calls.load(Ordering::SeqCst), 20);

    a.close().await;
    b.close().await;
    while server.join_next().await.is_some() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn requests_are_refused_once_those_arriving_hold_all_the_room_set_aside() {
    let a = Mesh::bind([53; 32], Reach::LocalOnly).await.expect("binds");
    let b = bind_with(
        54,
        Limits {
            max_reading_bytes: 4096,
            ..Limits::default()
        },
    )
    .await;
    let handler = recorder();
    let mut server = serve(&b, handler.clone());

    let refused = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        a.request(&b.address(), big_question(400_000)),
    )
    .await
    .expect("refused at once, not left waiting");
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(handler.calls.load(Ordering::SeqCst), 0);
    assert_eq!(b.intake.reading.load(Ordering::SeqCst), 0, "given back");

    // A request that fits is still answered.
    a.request(&b.address(), sync_request(&a))
        .await
        .expect("delivered");
    assert_eq!(handler.calls.load(Ordering::SeqCst), 1);

    a.close().await;
    b.close().await;
    while server.join_next().await.is_some() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connection_limit_refuses_additional_clients() {
    let a = Mesh::bind([55; 32], Reach::LocalOnly).await.expect("binds");
    let c = Mesh::bind([56; 32], Reach::LocalOnly).await.expect("binds");
    let b = bind_with(
        57,
        Limits {
            max_incoming: 1,
            ..Limits::default()
        },
    )
    .await;
    let handler = recorder();
    let mut server = serve(&b, handler.clone());

    a.request(&b.address(), sync_request(&a))
        .await
        .expect("the first connection is taken");
    assert_eq!(b.intake.incoming.load(Ordering::SeqCst), 1);
    let turned_away = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        c.request(&b.address(), sync_request(&c)),
    )
    .await
    .expect("turned away at once");
    assert!(
        matches!(turned_away, Err(TransportError::Unreachable(_))),
        "{turned_away:?}"
    );
    assert_eq!(handler.calls.load(Ordering::SeqCst), 1);
    assert_eq!(b.intake.incoming.load(Ordering::SeqCst), 1);
    a.request(&b.address(), sync_request(&a))
        .await
        .expect("the accepted connection remains usable");
    assert_eq!(handler.calls.load(Ordering::SeqCst), 2);

    c.close().await;
    a.close().await;
    b.close().await;
    while server.join_next().await.is_some() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connection_capacity_is_released_after_a_client_closes() {
    // A separate fixture keeps delayed Initial packets from the refusal check
    // from occupying this slot with an unrelated pending handshake.
    let a = Mesh::bind([58; 32], Reach::LocalOnly).await.expect("binds");
    let c = Mesh::bind([59; 32], Reach::LocalOnly).await.expect("binds");
    let b = bind_with(
        60,
        Limits {
            max_incoming: 1,
            ..Limits::default()
        },
    )
    .await;
    let handler = recorder();
    let mut server = serve(&b, handler.clone());

    a.request(&b.address(), sync_request(&a))
        .await
        .expect("the first connection is taken");
    assert_eq!(b.intake.incoming.load(Ordering::SeqCst), 1);
    a.close().await;
    let response = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while b.intake.incoming.load(Ordering::SeqCst) != 0 {
            assert!(b.intake.incoming.load(Ordering::SeqCst) <= 1);
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        c.request(&b.address(), sync_request(&c))
            .await
            .expect("there is room again")
    })
    .await
    .expect("a request succeeds within the existing connection-release deadline");
    assert!(matches!(response, PeerResponse::Synced { .. }));
    assert_eq!(b.intake.incoming.load(Ordering::SeqCst), 1);
    assert_eq!(handler.calls.load(Ordering::SeqCst), 2);

    c.close().await;
    b.close().await;
    while server.join_next().await.is_some() {}
}

#[tokio::test]
async fn a_topic_whose_listener_ended_is_forgotten_so_it_can_be_joined_again() {
    let topics = Topics::default();
    let topic = [8; 32];
    topics.lock().expect("not poisoned").insert(
        topic,
        Topic {
            join: 7,
            sender: None,
        },
    );
    // A later join of the same topic is not this listener's to forget.
    let other = [9; 32];
    topics.lock().expect("not poisoned").insert(
        other,
        Topic {
            join: 8,
            sender: None,
        },
    );
    for (topic, join) in [(topic, 7), (other, 99)] {
        listen_topic(
            n0_future::stream::iter([Err::<iroh_gossip::Event, _>("the link was lost")]),
            Arc::new(Heard::default()),
            Joining {
                topics: topics.clone(),
                gossip_peers: Arc::default(),
                topic,
                join,
            },
        )
        .await;
    }
    let left: Vec<[u8; 32]> = topics
        .lock()
        .expect("not poisoned")
        .keys()
        .copied()
        .collect();
    assert_eq!(left, vec![other]);
}

#[tokio::test]
async fn saving_a_group_record_leaves_no_unfinished_files_behind() {
    let dir = std::env::temp_dir().join(format!("sovra-mesh-saves-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = FileGroupStore::new(&dir);
    let record = GroupRecord::default();
    // Overlapping saves each write a file of their own before taking its place.
    let (first, second) = tokio::join!(store.save(&record), store.save(&record));
    first.expect("saved");
    second.expect("saved");
    assert_eq!(store.load().await.expect("loads"), record);
    let names: Vec<String> = std::fs::read_dir(&dir)
        .expect("the folder exists")
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    assert_eq!(names, vec!["group.json".to_owned()]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Knows nobody, like a computer asked by one outside all its groups.
struct Stranger(Arc<Recorder>);

#[async_trait::async_trait]
impl PeerHandler for Stranger {
    async fn handle(&self, from: DeviceId, request: PeerRequest) -> PeerResponse {
        self.0.handle(from, request).await
    }

    async fn knows(&self, _from: DeviceId) -> bool {
        false
    }
}

/// Regression (14.2): a computer outside every group could make this one hold
/// sixteen 8 MiB requests per connection. It now gets one small request at a time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_nobody_knows_may_only_send_a_small_request() {
    let a = Mesh::bind([71; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([72; 32], Reach::LocalOnly).await.expect("binds");
    let seen = recorder();
    let mut server = serve(&b, Arc::new(Stranger(seen.clone())));

    let refused = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        a.request(&b.address(), big_question(400_000)),
    )
    .await
    .expect("refused at once, not left waiting");
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(seen.calls.load(Ordering::SeqCst), 0);
    assert_eq!(b.intake.reading.load(Ordering::SeqCst), 0, "given back");

    // What a stranger may send (a request to join is this small) still arrives.
    a.request(&b.address(), sync_request(&a))
        .await
        .expect("delivered");
    assert_eq!(seen.calls.load(Ordering::SeqCst), 1);

    // The same large request from a computer that is known goes through.
    let c = Mesh::bind([73; 32], Reach::LocalOnly).await.expect("binds");
    let known = recorder();
    let mut c_server = serve(&c, known.clone());
    a.request(&c.address(), big_question(400_000))
        .await
        .expect("a known computer keeps the full allowance");
    assert_eq!(known.calls.load(Ordering::SeqCst), 1);

    a.close().await;
    b.close().await;
    c.close().await;
    while server.join_next().await.is_some() {}
    while c_server.join_next().await.is_some() {}
}

#[test]
fn a_small_frame_for_a_stranger_is_never_unpacked_past_its_own_limit() {
    let packed = frame(&big_question(400_000), true);
    assert!(unframe_within::<PeerRequest>(&packed, true, 64 * 1024).is_err());
    assert!(unframe_within::<PeerRequest>(&packed, true, MAX_PEER_MESSAGE_BYTES).is_ok());
}

/// Regression (14.16): a message of hundreds of kilobytes is packed and
/// unpacked where the runtime says heavy work goes, and a small one is not
/// sent there at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn large_messages_are_packed_and_unpacked_off_the_async_threads() {
    let a = Mesh::bind([81; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([82; 32], Reach::LocalOnly).await.expect("binds");
    let counted = |count: Arc<AtomicUsize>| -> RunBlocking {
        Arc::new(move |work| {
            count.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                let _ = tokio::task::spawn_blocking(work).await;
            })
        })
    };
    let (sent_off, served_off) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    a.offload_with(counted(sent_off.clone()));
    b.offload_with(counted(served_off.clone()));
    let handler = recorder();
    let mut server = serve(&b, handler.clone());

    a.request(&b.address(), sync_request(&a))
        .await
        .expect("a small request is answered");
    assert_eq!(sent_off.load(Ordering::SeqCst), 0, "small: done in place");
    assert_eq!(served_off.load(Ordering::SeqCst), 0);

    a.request(&b.address(), big_question(600_000))
        .await
        .expect("a large request is answered");
    assert_eq!(handler.calls.load(Ordering::SeqCst), 2, "and understood");
    assert_eq!(
        sent_off.load(Ordering::SeqCst),
        1,
        "packed off the async threads"
    );
    assert_eq!(served_off.load(Ordering::SeqCst), 1, "unpacked there too");

    a.close().await;
    b.close().await;
    while server.join_next().await.is_some() {}
}

/// Work handed over that never starts (a runtime shutting down) is done in
/// place, so a message is never lost to it.
#[tokio::test]
async fn heavy_work_nobody_ran_is_done_in_place() {
    let offload = Offload::default();
    let _ = offload.0.set(Arc::new(|_work| Box::pin(async {})));
    assert_eq!(offload.run(|| 7).await, Some(7));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unavailable_multicast_keeps_the_endpoint_and_direct_requests_alive() {
    use std::io::{Error, ErrorKind};

    // Native EHOSTUNREACH / WSAEHOSTUNREACH values. Also exercise portable
    // permission and interface errors without changing host network settings.
    let errors = [
        Error::from_raw_os_error(65),
        Error::from_raw_os_error(113),
        Error::from_raw_os_error(10065),
        Error::from(ErrorKind::HostUnreachable),
        Error::from(ErrorKind::PermissionDenied),
        Error::from(ErrorKind::AddrNotAvailable),
        Error::from(ErrorKind::NetworkDown),
    ];
    let peer = Mesh::bind_discovering([120; 32], Reach::LocalOnly, None, |_| {
        Err(Error::from(ErrorKind::PermissionDenied))
    })
    .await
    .expect("direct transport binds without a discovery listener");
    let recorder = Arc::new(Recorder {
        seen_from: std::sync::Mutex::new(Vec::new()),
        calls: AtomicUsize::new(0),
    });
    let mut server = serve(&peer, recorder.clone());
    let expected = errors.len();
    for (index, error) in errors.into_iter().enumerate() {
        let key = [u8::try_from(index + 121).unwrap(); 32];
        let mesh = Mesh::bind_discovering(key, Reach::LocalOnly, None, |_| Err(error))
            .await
            .expect("multicast is optional");
        assert!(!mesh.supports_nearby_pairing());
        mesh.set_pairing_open(Some(3));
        assert_eq!(mesh.nearby_pairing(3, 100).await, Vec::<PeerAddress>::new());
        mesh.set_pairing_open(None);
        let request = PeerRequest::Sync {
            group: GroupId([9; 32]),
            membership: BTreeSet::new(),
            knowledge: BTreeSet::new(),
            from: mesh.address(),
        };
        let reply = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            mesh.request(&peer.address(), request),
        )
        .await
        .expect("direct request completed")
        .expect("known address still works");
        assert!(matches!(reply, PeerResponse::Synced { .. }));
        mesh.close().await;
    }
    assert_eq!(recorder.calls.load(Ordering::SeqCst), expected);
    peer.close().await;
    while server.join_next().await.is_some() {}
}

#[test]
fn stale_discovery_cannot_match_after_an_interface_disappears() {
    let now = std::time::Instant::now();
    let heard = super::Heard {
        seen: now,
        address: PeerAddress {
            device: DeviceId([7; 32]),
            relay: None,
            addrs: Vec::new(),
        },
        tag: Some("test-tag".into()),
    };
    assert!(heard.matches("test-tag", now));
    assert!(!heard.matches("other", now));
    let expiry =
        std::time::Duration::from_millis(sovra_core::group::SHORT_CODE_LIFETIME_MS.unsigned_abs());
    assert!(!heard.matches("test-tag", now + expiry));
}

struct BlobServer {
    chunks: std::collections::BTreeMap<ContentHash, Bytes>,
    corrupt_hash: Option<ContentHash>,
    wrong_hash: Option<ContentHash>,
}

#[async_trait::async_trait]
impl PeerHandler for BlobServer {
    async fn handle(&self, _from: DeviceId, request: PeerRequest) -> PeerResponse {
        match request {
            PeerRequest::GetBlobChunk { hash, .. } => {
                if self.corrupt_hash == Some(hash) {
                    let mut bad = self.chunks.get(&hash).expect("exists").as_slice().to_vec();
                    bad[0] ^= 0xff;
                    return PeerResponse::BlobChunk {
                        hash,
                        data: Bytes::from(bad),
                    };
                }
                if self.wrong_hash == Some(hash)
                    && let Some((&other_hash, other_data)) =
                        self.chunks.iter().find(|(k, _)| **k != hash)
                {
                    return PeerResponse::BlobChunk {
                        hash: other_hash,
                        data: other_data.clone(),
                    };
                }
                match self.chunks.get(&hash) {
                    Some(data) => PeerResponse::BlobChunk {
                        hash,
                        data: data.clone(),
                    },
                    None => PeerResponse::Refused {
                        reason: Refusal::Malformed,
                    },
                }
            }
            PeerRequest::PakeStart { .. } | PeerRequest::PakeConfirm { .. } => {
                PeerResponse::Accepted
            }
            PeerRequest::Join { .. }
            | PeerRequest::Sync { .. }
            | PeerRequest::SyncCheck { .. }
            | PeerRequest::Push { .. }
            | PeerRequest::Ask { .. }
            | PeerRequest::JoinByCode { .. }
            | PeerRequest::ConfirmJoin { .. }
            | PeerRequest::Work { .. }
            | PeerRequest::WorkNext { .. }
            | PeerRequest::WorkCancel { .. }
            | PeerRequest::AuditSync { .. }
            | PeerRequest::Training { .. }
            | PeerRequest::Invites { .. }
            | PeerRequest::HeadDigest { .. } => PeerResponse::Refused {
                reason: Refusal::NotAMember,
            },
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_endpoints_exchange_multi_megabyte_chunked_file_over_v3_with_hash_checks() {
    use sovra_core::group::FILE_CHUNK_BYTES;

    let total_bytes = 3 * 1024 * 1024;
    let mut original = vec![0u8; total_bytes];
    getrandom::fill(&mut original).expect("random file");

    let mut manifest_hashes = Vec::new();
    let mut chunks = std::collections::BTreeMap::new();
    for piece in original.chunks(FILE_CHUNK_BYTES) {
        let hash = ContentHash::of(piece);
        manifest_hashes.push(hash);
        chunks.insert(hash, Bytes::from(piece));
    }
    assert_eq!(manifest_hashes.len(), 12);

    let sender = Mesh::bind([91; 32], Reach::LocalOnly).await.expect("binds");
    let receiver = Mesh::bind([92; 32], Reach::LocalOnly).await.expect("binds");
    let corrupt_target = manifest_hashes[0];
    let wrong_target = manifest_hashes[1];
    let handler = Arc::new(BlobServer {
        chunks,
        corrupt_hash: None,
        wrong_hash: None,
    });
    let mut server = serve(&sender, handler);

    let group = GroupId([42; 32]);
    let mut reassembled = Vec::with_capacity(total_bytes);
    for (idx, hash) in manifest_hashes.iter().enumerate() {
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            receiver.request(
                &sender.address(),
                PeerRequest::GetBlobChunk {
                    group,
                    hash: *hash,
                    chunk_index: Some(u32::try_from(idx).expect("fits")),
                },
            ),
        )
        .await
        .expect("answers in time")
        .expect("chunk delivered");
        let PeerResponse::BlobChunk {
            hash: got_hash,
            data,
        } = response
        else {
            panic!("expected BlobChunk, got {response:?}");
        };
        assert_eq!(got_hash, *hash);
        assert_eq!(ContentHash::of(data.as_slice()), *hash);
        reassembled.extend_from_slice(data.as_slice());
    }
    assert_eq!(reassembled, original);

    let negotiated = receiver
        .pool
        .lock()
        .expect("not poisoned")
        .get(&sender.this_device())
        .map(|pooled| pooled.connection.alpn().to_vec());
    assert_eq!(negotiated.as_deref(), Some(PEER_ALPN_V3));

    // A corrupt chunk or mismatched hash returned by a peer must be rejected.
    let bad_sender = Mesh::bind([93; 32], Reach::LocalOnly).await.expect("binds");
    let mut bad_chunks = std::collections::BTreeMap::new();
    for piece in original.chunks(FILE_CHUNK_BYTES).take(2) {
        let hash = ContentHash::of(piece);
        bad_chunks.insert(hash, Bytes::from(piece));
    }
    let mut bad_server = serve(
        &bad_sender,
        Arc::new(BlobServer {
            chunks: bad_chunks,
            corrupt_hash: Some(corrupt_target),
            wrong_hash: Some(wrong_target),
        }),
    );
    assert!(
        receiver
            .request(
                &bad_sender.address(),
                PeerRequest::GetBlobChunk {
                    group,
                    hash: corrupt_target,
                    chunk_index: Some(0),
                },
            )
            .await
            .is_err(),
        "corrupt blob chunk must fail"
    );
    assert!(
        receiver
            .request(
                &bad_sender.address(),
                PeerRequest::GetBlobChunk {
                    group,
                    hash: wrong_target,
                    chunk_index: Some(1),
                },
            )
            .await
            .is_err(),
        "mismatched blob chunk hash must fail"
    );

    // Direct client-side verification of a tampered binary v3 BlobChunk frame.
    let good = b"authentic chunk bytes";
    let good_hash = ContentHash::of(good);
    let mut bad_frame = vec![FRAME_V3_BLOB_CHUNK];
    bad_frame.extend_from_slice(good_hash.as_bytes());
    bad_frame.extend_from_slice(b"tampered! chunk bytes");
    assert_eq!(
        unframe_response_off(
            bad_frame,
            WireProtocol::ChunkedV3,
            MAX_PEER_MESSAGE_BYTES,
            &Offload::default()
        )
        .await,
        Err(TransportError::Protocol("blob chunk hash mismatch".into()))
    );

    sender.close().await;
    receiver.close().await;
    bad_sender.close().await;
    while server.join_next().await.is_some() {}
    while bad_server.join_next().await.is_some() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stranger_may_send_small_pake_messages_but_not_oversized_or_binary_requests() {
    let a = Mesh::bind([94; 32], Reach::LocalOnly).await.expect("binds");
    let b = Mesh::bind([95; 32], Reach::LocalOnly).await.expect("binds");
    let seen = recorder();
    let mut server = serve(&b, Arc::new(Stranger(seen.clone())));

    let pake_start = PeerRequest::PakeStart {
        group: None,
        hint: 3,
        peer_share: Bytes::from(vec![7u8; 32]),
        person: sovra_core::group::PersonId([1; 32]),
        computer_name: "Phone".into(),
        from: a.address(),
    };
    a.request(&b.address(), pake_start)
        .await
        .expect("small PakeStart allowed for stranger");

    let pake_confirm = PeerRequest::PakeConfirm {
        client_confirm: [5u8; 32],
        matches: true,
    };
    a.request(&b.address(), pake_confirm)
        .await
        .expect("small PakeConfirm allowed for stranger");
    assert_eq!(seen.calls.load(Ordering::SeqCst), 2);

    // Oversized compressible PakeStart (> 64 KiB unpacked) from stranger is refused before handler runs.
    let huge_compressible_pake = PeerRequest::PakeStart {
        group: None,
        hint: 3,
        peer_share: Bytes::from(vec![9u8; 80 * 1024]),
        person: sovra_core::group::PersonId([1; 32]),
        computer_name: "Big".into(),
        from: a.address(),
    };
    assert_eq!(
        a.request(&b.address(), huge_compressible_pake)
            .await
            .expect("returns refused instead of calling handler"),
        PeerResponse::Refused {
            reason: Refusal::Malformed
        }
    );
    assert_eq!(seen.calls.load(Ordering::SeqCst), 2);

    // Oversized incompressible PakeStart (> 64 KiB on the wire) resets the stream before unpacking.
    let mut noisy = vec![0u8; 80 * 1024];
    getrandom::fill(&mut noisy).expect("random bytes");
    let huge_wire_pake = PeerRequest::PakeStart {
        group: None,
        hint: 3,
        peer_share: Bytes::from(noisy),
        person: sovra_core::group::PersonId([1; 32]),
        computer_name: "BigWire".into(),
        from: a.address(),
    };
    assert!(a.request(&b.address(), huge_wire_pake).await.is_err());
    assert_eq!(seen.calls.load(Ordering::SeqCst), 2);

    // Binary BlobChunk frame tag (0x02) is never accepted as a request.
    let hash = ContentHash::of(b"nope");
    let mut raw = vec![FRAME_V3_BLOB_CHUNK];
    raw.extend_from_slice(hash.as_bytes());
    raw.extend_from_slice(b"nope");
    assert!(
        unframe_request_off(raw, WireProtocol::ChunkedV3, 64 * 1024, &Offload::default())
            .await
            .is_err()
    );

    a.close().await;
    b.close().await;
    while server.join_next().await.is_some() {}
}
