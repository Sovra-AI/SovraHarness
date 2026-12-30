import sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
G='crates/sovra-runtime/tests/groups.rs'
sub(G,[
('''#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn something_shared_with_just_one_person_never_reaches_anyone_else() {
    let net = Arc::new(Network::default());
    let mum = Computer::start(&net, 41);
    let dad = Computer::start(&net, 42);
    let sam = Computer::start(&net, 43);
''','''/// Mum, Dad and Sam in one group, with something only Mum and Dad can read.
/// The last is the lane it is kept in.
async fn a_secret_between_two_of_three(
    net: &Arc<Network>,
) -> (Computer, Computer, Computer, sovra_core::group::LaneId) {
    let mum = Computer::start(net, 41);
    let dad = Computer::start(net, 42);
    let sam = Computer::start(net, 43);
'''),
('''    assert!(matches!(party.space, sovra_core::group::Space::Pair { .. }));

''','''    assert!(matches!(party.space, sovra_core::group::Space::Pair { .. }));
    let pair_lane = party.space.lane(&roster.group);
    (mum, dad, sam, pair_lane)
}

/// A changed Sovra can ask for anything. What it asks for in answer to a
/// catch-up is sent only if it is for the people of that computer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_that_asks_for_what_two_others_share_is_not_sent_it() {
    let net = Arc::new(Network::default());
    let (mum, _dad, sam, pair_lane) = a_secret_between_two_of_three(&net).await;
    mum.send(GroupCommand::Share {
        text: "Bins go out on Tuesday".into(),
        about: Vec::new(),
        with: None,
    });
    sam.knowledge(|details| has(details, "Bins go out")).await;
    let everything: Vec<_> = {
        let record = mum.store.0.lock().expect("not poisoned");
        record.knowledge.iter().map(KnowledgeOp::hash).collect()
    };
    // Sam's answers now ask for every one of Mum's entries, by name.
    net.older.lock().expect("not poisoned").insert(sam.device);
    *net.greedy.lock().expect("not poisoned") = Some((sam.device, everything));
    net.pushed.lock().expect("not poisoned").clear();
    mum.send(GroupCommand::CheckNow);
    let sent = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let sent: Vec<_> = {
                let pushed = net.pushed.lock().expect("not poisoned");
                let to_sam = pushed.iter().filter(|(to, _)| *to == sam.device);
                to_sam.map(|(_, op)| op.clone()).collect()
            };
            if !sent.is_empty() {
                return sent;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("what Sam may have is sent again");
    assert!(sent.iter().all(|op| op.unsigned().lane != pair_lane));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn something_shared_with_just_one_person_never_reaches_anyone_else() {
    let net = Arc::new(Network::default());
    let (mum, _dad, sam, pair_lane) = a_secret_between_two_of_three(&net).await;

'''),
('''    assert!(!has(&seen, "surprise party"));
    let pair_lane = party.space.lane(&roster.group);
''','''    assert!(!has(&seen, "surprise party"));
'''),
('''        match &request {
            PeerRequest::SyncCheck { .. } => {
                let mut asked''','''        if let PeerRequest::Push { knowledge, .. } = &request {
            let mut pushed = self.net.pushed.lock().expect("not poisoned");
            pushed.extend(knowledge.iter().map(|op| (to.device, op.clone())));
        }
        match &request {
            PeerRequest::SyncCheck { .. } => {
                let mut asked'''),
('''        if let PeerResponse::AuditEntries { entries } = &mut response
''','''        if let PeerResponse::Synced { want_knowledge, .. } = &mut response
            && let Some((who, wants)) = &*self.net.greedy.lock().expect("not poisoned")
            && *who == to.device
        {
            want_knowledge.extend(wants.iter().copied());
        }
        if let PeerResponse::AuditEntries { entries } = &mut response
'''),
('''    /// How many of each catch-up question every computer was sent:
''','''    /// A computer whose Sovra was changed: it asks for these when it is caught
    /// up with, whoever they are for.
    greedy: Mutex<Option<(DeviceId, Vec<OpHash>)>>,
    /// Every shared item that was sent, and to whom.
    pushed: Mutex<Vec<(DeviceId, KnowledgeOp)>>,
    /// How many of each catch-up question every computer was sent:
'''),
('''    GroupStoreError, GroupTransport, PeerAddress, PeerHandler, PeerRequest, PeerResponse, Role,
''','''    GroupStoreError, GroupTransport, KnowledgeOp, OpHash, PeerAddress, PeerHandler, PeerRequest,
    PeerResponse, Role,
'''),
])
