//! Two Sovra computers form a group and share over the real network stack.
//!
//! Each computer is a full runtime with the production adapters the app wires up:
//! an iroh endpoint (`sovra-mesh`, direct connections only, as with
//! `SOVRA_GROUP_REACH=local`) holding its own device key, and a `FileGroupStore` in
//! its own folder. Only the GUI is missing; every command goes through `Client` as the
//! UI sends it.

use std::sync::Arc;
use std::time::Duration;

use sovra_core::artifacts::ArtifactKind;
use sovra_core::group::{
    DetailStatus, FederatedSettings, GroupCommand, GroupEvent, GroupState, Role, SharedArtifact,
};
use sovra_core::{AgentConfig, Command, Event};
use sovra_runtime::{Client, GroupServices, RuntimeServices};

#[path = "two_computers/training.rs"]
mod training;

const WAIT: Duration = Duration::from_secs(60);

struct Computer {
    client: Client,
    events: async_channel::Receiver<Event>,
    dir: TempDir,
}

/// A folder removed when the test ends.
struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Computer {
    fn start(name: &str, key: u8) -> Self {
        Self::start_remembering(name, key, &[])
    }

    /// A computer whose own memory already holds `facts` (in-memory `SurrealDB`).
    fn start_remembering(name: &str, key: u8, facts: &[&str]) -> Self {
        Self::configured(name, key, facts, false, true)
    }

    fn configured(name: &str, key: u8, facts: &[&str], training: bool, fresh: bool) -> Self {
        Self::open(
            name,
            [key; 32],
            facts,
            training,
            fresh,
            sovra_mesh::Reach::LocalOnly,
        )
    }

    /// A computer that can never be reached directly: everything it sends and
    /// receives crosses a relay on the internet. Its key is new each run, so two
    /// runs at once never look like one computer to the relay.
    fn far_away(name: &str) -> Self {
        use std::hash::{Hash as _, Hasher as _};
        let mut key = [0u8; 32];
        for (index, chunk) in key.chunks_mut(8).enumerate() {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (
                std::time::SystemTime::now(),
                std::process::id(),
                name,
                index,
            )
                .hash(&mut hasher);
            chunk.copy_from_slice(&hasher.finish().to_le_bytes());
        }
        Self::open(name, key, &[], false, true, sovra_mesh::Reach::RelayOnly)
    }

    fn open(
        name: &str,
        key: [u8; 32],
        facts: &[&str],
        training: bool,
        fresh: bool,
        reach: sovra_mesh::Reach,
    ) -> Self {
        let facts: Vec<String> = facts.iter().map(|fact| (*fact).to_owned()).collect();
        let memory: Option<sovra_runtime::MemoryFactory> = (!facts.is_empty()).then(|| {
            Box::new(move || {
                Box::pin(async move {
                    use sovra_core::MemoryStore as _;
                    let store = sovra_store_surreal::SurrealStore::open(
                        sovra_store_surreal::StoreConfig::in_memory(),
                    )
                    .await?;
                    store.set_memory_enabled(true).await?;
                    // Notes keep their own source, as details saved from chat do.
                    for text in facts {
                        store.remember_note(sovra_core::MemoryNote { text }).await?;
                    }
                    Ok(Arc::new(store) as Arc<dyn sovra_core::MemoryStore>)
                }) as sovra_runtime::MemoryStoreFuture
            }) as sovra_runtime::MemoryFactory
        });
        let dir =
            std::env::temp_dir().join(format!("sovra-two-computers-{}-{name}", std::process::id()));
        if fresh {
            let _ = std::fs::remove_dir_all(&dir);
        }
        let store_dir = dir.join("groups");
        let client = sovra_runtime::start_with_services(
            "two-computers",
            AgentConfig::default(),
            RuntimeServices {
                training: training.then(|| sovra_runtime::TrainingConfig {
                    engine: Arc::new(sovra_train::BurnTrainingEngine::processor()),
                    directory: dir.join("training"),
                    outlets: None,
                    tuner: None,
                }),
                memory,
                groups: Some(GroupServices {
                    transport: Box::new(move |relay: Option<String>| {
                        Box::pin(async move {
                            sovra_mesh::Mesh::bind_with_relay(key, reach, relay.as_deref())
                                .await
                                .map(|mesh| {
                                    Arc::new(mesh) as Arc<dyn sovra_core::group::GroupTransport>
                                })
                                .map_err(|_| sovra_core::group::GroupProblem::NoNetwork)
                        })
                    }),
                    store: Arc::new(sovra_mesh::FileGroupStore::new(store_dir.clone())),
                    qr: None,
                    helper_model: None,
                    more: Some(Arc::new(sovra_mesh::FileGroupStores::new(store_dir))),
                    network: None,
                    blobs_dir: None,
                    downloads: None,
                }),
                ..RuntimeServices::default()
            },
        )
        .expect("runtime starts");
        let events = client.events();
        Self {
            client,
            events,
            dir: TempDir(dir),
        }
    }

    fn send(&self, command: GroupCommand) {
        self.client
            .send(Command::Group(command))
            .expect("runtime accepts commands");
    }

    /// Like [`Self::wait`], but gives up quietly after `within`.
    async fn try_wait<T>(
        &self,
        within: Duration,
        mut pred: impl FnMut(GroupEvent) -> Option<T>,
    ) -> Option<T> {
        tokio::time::timeout(within, async {
            loop {
                if let Event::Group(event) = self.events.recv().await.expect("runtime running")
                    && let Some(found) = pred(*event)
                {
                    return found;
                }
            }
        })
        .await
        .ok()
    }

    async fn wait<T>(&self, what: &str, mut pred: impl FnMut(GroupEvent) -> Option<T>) -> T {
        tokio::time::timeout(WAIT, async {
            loop {
                if let Event::Group(event) = self.events.recv().await.expect("runtime running") {
                    if let GroupEvent::Problem(problem) = &*event {
                        assert!(
                            what.starts_with("problem"),
                            "unexpected problem while waiting for {what}: {}",
                            problem.message()
                        );
                    }
                    if let Some(found) = pred(*event) {
                        return found;
                    }
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
    }

    async fn roster(&self, what: &str, pred: impl Fn(&GroupState) -> bool) -> GroupState {
        self.wait(what, |event| match event {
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

    async fn artifacts(
        &self,
        what: &str,
        pred: impl Fn(&[SharedArtifact]) -> bool,
    ) -> Vec<SharedArtifact> {
        self.wait(what, |event| match event {
            GroupEvent::Artifacts(artifacts) if pred(&artifacts) => Some(artifacts),
            _ => None,
        })
        .await
    }
}

/// Closing used to take five seconds every time: the group network was dropped
/// without being closed, so its own tasks were still there when the wait for
/// them ran out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_with_groups_and_a_memory_closes_at_once() {
    let computer = Computer::start_remembering("closing", 61, &["The office key is blue."]);
    computer.send(GroupCommand::Load);
    computer
        .wait("its groups", |event| {
            matches!(event, GroupEvent::Loaded { .. }).then_some(())
        })
        .await;
    let asked = std::time::Instant::now();
    computer
        .client
        .send(Command::Shutdown)
        .expect("runtime accepts commands");
    tokio::time::timeout(WAIT, async {
        while !matches!(computer.events.recv().await, Ok(Event::Stopped) | Err(_)) {}
    })
    .await
    .expect("the runtime stops");
    // What went wrong once was a network nobody closed: the runtime then waited for it
    // until it gave up, which is always five seconds. Closing takes about one, and up to
    // three on a computer that is busy with other tests.
    let took = asked.elapsed();
    assert!(took < Duration::from_secs(4), "closing took {took:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_computers_form_a_group_and_share_over_the_real_network() {
    let mum = Computer::start_remembering(
        "mum",
        31,
        &[
            "User's dentist is Dr Patel",
            "User's dentist bill is PURPLE HERON, the dentist says",
        ],
    );
    let dad = Computer::start("dad", 32);

    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Mum's laptop".into(),
    });
    mum.roster("the new group", |state| state.name == "Family")
        .await;

    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum
        .wait("an invite link", |event| match event {
            GroupEvent::InviteReady { link, .. } => Some(link),
            _ => None,
        })
        .await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Dad's desktop".into(),
    });
    let joined = dad
        .roster("Dad in the group", |state| state.people.len() == 2)
        .await;
    assert_eq!(joined.name, "Family");

    // A detail from Dad reaches Mum, attributed.
    dad.send(GroupCommand::Share {
        text: "The boiler service is booked for 12 March".into(),
        about: vec!["boiler".into()],
        with: None,
    });
    let details = mum
        .wait("Dad's detail on Mum's laptop", |event| match event {
            GroupEvent::Knowledge(details)
                if details.iter().any(|d| d.text.contains("12 March")) =>
            {
                Some(details)
            }
            _ => None,
        })
        .await;
    let boiler = details
        .iter()
        .find(|d| d.text.contains("12 March"))
        .expect("shared");
    assert_eq!(boiler.shared_by, "Dad");
    assert_eq!(boiler.computer, "Dad's desktop");

    // Mum shares her list; Dad receives it, edits his copy and shares it back.
    mum.send(GroupCommand::ShareArtifact {
        title: "Shopping list".into(),
        kind: ArtifactKind::Checklist,
        language: String::new(),
        content: "- milk\n- eggs".into(),
        new_version_of: None,
        local_id: "art-list".into(),
        with: None,
        space: None,
        request_id: None,
    });
    let received = dad
        .artifacts("Mum's list on Dad's desktop", |artifacts| {
            artifacts.iter().any(|a| a.title == "Shopping list")
        })
        .await;
    let list = received
        .iter()
        .find(|a| a.title == "Shopping list")
        .expect("shared")
        .clone();
    assert_eq!(list.shared_by, "Mum");
    dad.send(GroupCommand::ShareArtifact {
        title: "Shopping list".into(),
        kind: ArtifactKind::Checklist,
        language: String::new(),
        content: "- milk\n- eggs\n- bread".into(),
        new_version_of: Some(list.id),
        local_id: "art-dads-copy".into(),
        with: None,
        space: None,
        request_id: None,
    });
    let back = mum
        .artifacts("Dad's new version on Mum's laptop", |artifacts| {
            artifacts.iter().any(|a| a.content.contains("bread"))
        })
        .await;
    let newest = back
        .iter()
        .find(|a| a.content.contains("bread"))
        .expect("new version");
    assert_eq!(newest.shared_by, "Dad");
    assert_eq!(newest.replaces, vec![list.id]);
    assert!(matches!(
        back.iter().find(|a| a.id == list.id).expect("kept").status,
        DetailStatus::Replaced { .. }
    ));

    // What is saved on disk is sealed: none of the shared words appear in either record.
    for computer in [&mum, &dad] {
        let saved = std::fs::read_to_string(computer.dir.0.join("groups").join("group.json"))
            .expect("the group record is saved");
        for words in ["12 March", "bread", "Shopping list"] {
            assert!(!saved.contains(words), "{words:?} is readable on disk");
        }
    }

    // Federated recall: nothing comes back until Mum lets the group ask her memory.
    dad.send(GroupCommand::AskGroup {
        question: "who is the dentist".into(),
    });
    let none = dad
        .wait("answers while Mum isn't answering", |event| match event {
            GroupEvent::Answers { answers, .. } => Some(answers),
            _ => None,
        })
        .await;
    assert_eq!(none, Vec::new(), "answering starts off");
    mum.send(GroupCommand::SetFederated(FederatedSettings {
        answer: true,
        ask: false,
        ..FederatedSettings::default()
    }));
    mum.wait("Mum's answering switched on", |event| match event {
        GroupEvent::Federated { settings, .. } if settings.answer => Some(()),
        _ => None,
    })
    .await;
    // Dad's earlier unanswered ask put Mum on a short cooldown for automatic recall;
    // an explicit "Ask my group" always asks. Nothing is ticked yet.
    dad.send(GroupCommand::AskGroup {
        question: "who is the dentist".into(),
    });
    let none = dad
        .wait("answers while nothing is ticked", |event| match event {
            GroupEvent::Answers { answers, .. } => Some(answers),
            _ => None,
        })
        .await;
    assert_eq!(none, Vec::new(), "nothing is answered until it is ticked");
    mum.send(GroupCommand::ListAnswerChoices {
        search: "dr patel".into(),
        after: None,
    });
    let choices = mum
        .wait("Mum's list of details", |event| match event {
            GroupEvent::AnswerChoices(found) => Some(*found),
            _ => None,
        })
        .await;
    assert!(!choices.failed);
    assert_eq!(choices.choices.len(), 1);
    assert_eq!(choices.choices[0].said, "Mum's dentist is Dr Patel");
    mum.send(GroupCommand::SetAnswerDetail {
        id: choices.choices[0].id.clone(),
        on: true,
    });
    mum.wait("one detail Mum can answer with", |event| match event {
        GroupEvent::AnswerReady { ready, .. } if ready.details == 1 => Some(()),
        _ => None,
    })
    .await;
    dad.send(GroupCommand::AskGroup {
        question: "who is the dentist".into(),
    });
    let answers = dad
        .wait("Mum's answer", |event| match event {
            GroupEvent::Answers { answers, .. } if !answers.is_empty() => Some(answers),
            _ => None,
        })
        .await;
    assert_eq!(
        answers.len(),
        1,
        "the other detail about the dentist is not ticked"
    );
    assert_eq!(answers[0].from, "Mum");
    assert_eq!(answers[0].computer, "Mum's laptop");
    assert!(
        answers[0].statement.contains("Mum's dentist is Dr Patel"),
        "reworded for the group: {}",
        answers[0].statement
    );
    let log = mum
        .wait("Mum's log of the question", |event| match event {
            GroupEvent::Federated { recent, .. }
                if recent.first().is_some_and(|ask| ask.answered > 0) =>
            {
                Some(recent)
            }
            _ => None,
        })
        .await;
    assert_eq!(log[0].asked_by, "Dad");
    assert_eq!(log[0].question, "who is the dentist");
    assert_eq!(log[1].answered, 0, "asked before anything was ticked");
    // What left Mum's memory is in her signed history, checked with real Ed25519 keys.
    let history = mum
        .wait("Mum's audit history", |event| match event {
            GroupEvent::Audit(summary) if summary.given_out >= 1 => Some(summary),
            _ => None,
        })
        .await;
    assert!(history.checked);
    assert_eq!(
        history.recent[0].words,
        "A memory was read by a group member"
    );
    // Dad's computer copies Mum's history, hears her signed checkpoint over real
    // iroh-gossip, checks it against his copy and signs for it.
    let mut vouched = None;
    for _ in 0..15 {
        dad.send(GroupCommand::Load);
        mum.send(GroupCommand::Load);
        vouched = mum
            .try_wait(Duration::from_secs(2), |event| match event {
                GroupEvent::Audit(summary) if summary.witnesses >= 1 => Some(summary),
                _ => None,
            })
            .await;
        if vouched.is_some() {
            break;
        }
    }
    let vouched = vouched.expect("Dad's computer vouched for Mum's history over gossip");
    assert!(vouched.witnessed_records >= 1);

    // Mum removes Dad; his computer leaves the group.
    let dad_person = joined
        .people
        .values()
        .find(|member| member.name == "Dad")
        .expect("Dad")
        .person;
    mum.send(GroupCommand::RemovePerson { person: dad_person });
    dad.wait("Dad's computer leaving", |event| {
        matches!(event, GroupEvent::LeftGroup).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_computers_in_the_same_room_join_by_code_and_matching_pictures() {
    let mum = Computer::start("code-mum", 81);
    let dad = Computer::start("code-dad", 82);
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Mum's laptop".into(),
    });
    mum.roster("the new group", |state| state.name == "Family")
        .await;
    mum.send(GroupCommand::ShowShortCode {
        kind: sovra_core::group::InviteKind::Person {
            name: "Dad".into(),
            role: Role::Member,
        },
    });
    let code = mum
        .wait("a same-room code", |event| match event {
            GroupEvent::ShortCodeReady { code, .. } => Some(code),
            _ => None,
        })
        .await;
    dad.send(GroupCommand::JoinWithCode {
        code,
        computer_name: "Dad's desktop".into(),
    });
    let pictures = |event| match event {
        GroupEvent::Pairing(sovra_core::group::PairingStep::CodeReady(code)) => Some(code),
        _ => None,
    };
    let on_dads = dad.wait("pictures on Dad's screen", pictures).await;
    let on_mums = mum.wait("pictures on Mum's screen", pictures).await;
    assert_eq!(on_dads, on_mums);
    dad.send(GroupCommand::ConfirmCode { matches: true });
    mum.send(GroupCommand::ConfirmCode { matches: true });
    let joined = dad
        .roster("Dad in the group by code", |state| state.people.len() == 2)
        .await;
    assert_eq!(joined.name, "Family");
}

/// Two computers that can never connect directly, as in two homes whose routers
/// block everything else: the invite, the join and every share cross n0's relays
/// on the real internet. Needs the internet, so it runs only when asked:
/// `cargo test -p sovra-app --test integration two_computers::two_computers_far_apart -- --ignored`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the internet: talks through n0's public relays"]
async fn two_computers_far_apart_form_a_group_and_share_through_a_relay() {
    let mum = Computer::far_away("far-mum");
    let dad = Computer::far_away("far-dad");

    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Mum's laptop".into(),
    });
    mum.roster("the new group", |state| state.name == "Family")
        .await;
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum
        .wait("an invite link", |event| match event {
            GroupEvent::InviteReady { link, .. } => Some(link),
            _ => None,
        })
        .await;
    let read = sovra_core::group::JoinLink::parse(&link, sovra_core::Timestamp(0))
        .expect("a link Sovra made");
    assert!(
        read.relay.is_some(),
        "a link made straight after starting still says how to reach Mum from afar"
    );
    assert!(read.addrs.is_empty(), "no direct address to fall back on");

    dad.send(GroupCommand::Join {
        link,
        computer_name: "Dad's desktop".into(),
    });
    dad.roster("Dad in the group", |state| state.people.len() == 2)
        .await;

    // A note one way, and a document far bigger than a note the other way.
    dad.send(GroupCommand::Share {
        text: "The boiler service is booked for 12 March".into(),
        about: vec!["boiler".into()],
        with: None,
    });
    mum.wait("Dad's detail on Mum's laptop", |event| match event {
        GroupEvent::Knowledge(details) if details.iter().any(|d| d.text.contains("12 March")) => {
            Some(())
        }
        _ => None,
    })
    .await;
    let letter = "A long letter to the family.\n".repeat(15_000);
    mum.send(GroupCommand::ShareArtifact {
        title: "Family letter".into(),
        kind: ArtifactKind::Checklist,
        language: String::new(),
        content: letter.clone(),
        new_version_of: None,
        local_id: "art-letter".into(),
        with: None,
        space: None,
        request_id: None,
    });
    let received = dad
        .artifacts("Mum's letter on Dad's desktop", |artifacts| {
            artifacts.iter().any(|a| a.title == "Family letter")
        })
        .await;
    assert_eq!(
        received
            .iter()
            .find(|a| a.title == "Family letter")
            .map(|a| a.content.len()),
        Some(letter.len()),
        "the whole document arrived"
    );

    // Both screens can say the connection is relayed.
    for (computer, who) in [(&mum, "Mum"), (&dad, "Dad")] {
        computer.send(GroupCommand::CheckNow);
        computer
            .wait(&format!("{who}'s relayed route"), |event| match event {
                GroupEvent::Network(network)
                    if network.reach == sovra_core::group::Reachability::Anywhere
                        && network
                            .routes
                            .values()
                            .any(|route| *route == sovra_core::group::Route::Relayed) =>
                {
                    Some(())
                }
                _ => None,
            })
            .await;
    }
}

// ---- two processes on two networks -------------------------------------------
//
// The next two tests are one run split across two programs, so each can be
// started on a different network (two machines, or two network namespaces each
// behind its own router). They meet through the files in `SOVRA_FAR_DIR`, as
// people do through an email: the inviter leaves the link there.
//
//   SOVRA_FAR_DIR=/shared/dir cargo test -p sovra-app --test integration \
//       two_computers::far_network_inviter -- --ignored --exact
//   SOVRA_FAR_DIR=/shared/dir cargo test -p sovra-app --test integration \
//       two_computers::far_network_joiner -- --ignored --exact

fn far_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(
        std::env::var_os("SOVRA_FAR_DIR").expect("SOVRA_FAR_DIR names a folder both sides share"),
    )
}

/// Waits for the other program to leave `name` in the shared folder.
async fn far_file(name: &str) -> String {
    let path = far_dir().join(name);
    tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            if let Ok(text) = std::fs::read_to_string(&path)
                && !text.is_empty()
            {
                return text;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the other side never wrote {name}"))
}

fn far_note(name: &str, text: &str) {
    let path = far_dir().join(name);
    let partial = far_dir().join(format!("{name}.partial"));
    std::fs::write(&partial, text).expect("the shared folder is writable");
    std::fs::rename(&partial, &path).expect("the shared folder is writable");
}

impl Computer {
    /// A computer with ordinary internet reach and a key that is new each run.
    fn on_the_internet(name: &str) -> Self {
        use std::hash::{Hash as _, Hasher as _};
        let mut key = [0u8; 32];
        for (index, chunk) in key.chunks_mut(8).enumerate() {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (
                std::time::SystemTime::now(),
                std::process::id(),
                name,
                index,
            )
                .hash(&mut hasher);
            chunk.copy_from_slice(&hasher.finish().to_le_bytes());
        }
        if std::env::var_os("SOVRA_FAR_LOG").is_some() {
            let _ = tracing_subscriber::fmt()
                .with_env_filter("sovra_mesh=debug,sovra_runtime=debug,iroh=warn")
                .with_writer(std::io::stderr)
                .with_ansi(false)
                .try_init();
        }
        // `SOVRA_FAR_REACH=relay` keeps every packet on a relay, for a network
        // where nothing else gets through.
        let reach = if std::env::var_os("SOVRA_FAR_REACH").is_some_and(|value| value == "relay") {
            sovra_mesh::Reach::RelayOnly
        } else {
            sovra_mesh::Reach::Internet
        };
        Self::open(name, key, &[], false, true, reach)
    }

    /// Watches how this computer reaches the other one for `watch` and returns
    /// every route it saw, in order. It only listens: a relay passes little, and
    /// asking again and again would crowd out the document being sent.
    async fn routes_seen(&self, watch: Duration) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        let until = tokio::time::Instant::now() + watch;
        loop {
            let left = until.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                return seen;
            }
            let Some(route) = self
                .try_wait(left, |event| match event {
                    GroupEvent::Network(network) if !network.checking => {
                        Some(network.routes.values().next().copied())
                    }
                    _ => None,
                })
                .await
            else {
                return seen;
            };
            let label = match route {
                Some(sovra_core::group::Route::Direct) => "direct",
                Some(sovra_core::group::Route::Relayed) => "relayed",
                None => "none",
            };
            if seen.last().map(String::as_str) != Some(label) {
                seen.push(label.to_owned());
            }
            if label == "direct" {
                return seen;
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "one half of a two-network run: needs SOVRA_FAR_DIR and the joiner"]
async fn far_network_inviter() {
    let started = std::time::Instant::now();
    let mum = Computer::on_the_internet("net-mum");
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "Mum's laptop".into(),
    });
    mum.roster("the new group", |state| state.name == "Family")
        .await;
    mum.send(GroupCommand::InvitePerson {
        name: "Dad".into(),
        role: Role::Member,
    });
    let link = mum
        .wait("an invite link", |event| match event {
            GroupEvent::InviteReady { link, .. } => Some(link),
            _ => None,
        })
        .await;
    far_note("link", &link);
    mum.roster("Dad in the group", |state| state.people.len() == 2)
        .await;
    let joined = started.elapsed();

    mum.wait("Dad's note on Mum's laptop", |event| match event {
        GroupEvent::Knowledge(details) if details.iter().any(|d| d.text.contains("12 March")) => {
            Some(())
        }
        _ => None,
    })
    .await;
    let letter = "A long letter to the family.\n".repeat(15_000);
    let sent = std::time::Instant::now();
    mum.send(GroupCommand::ShareArtifact {
        title: "Family letter".into(),
        kind: ArtifactKind::Checklist,
        language: String::new(),
        content: letter,
        new_version_of: None,
        local_id: "art-letter".into(),
        with: None,
        space: None,
        request_id: None,
    });
    let routes = mum.routes_seen(Duration::from_secs(45)).await;
    let arrived = far_file("joiner").await;
    far_note(
        "inviter",
        &format!(
            "joined after {joined:?}; routes {routes:?}; letter confirmed {:?} after sending; joiner said: {arrived}",
            sent.elapsed()
        ),
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "one half of a two-network run: needs SOVRA_FAR_DIR and the inviter"]
async fn far_network_joiner() {
    let link = far_file("link").await;
    let started = std::time::Instant::now();
    let dad = Computer::on_the_internet("net-dad");
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Dad's desktop".into(),
    });
    dad.roster("Dad in the group", |state| state.people.len() == 2)
        .await;
    let joined = started.elapsed();
    dad.send(GroupCommand::Share {
        text: "The boiler service is booked for 12 March".into(),
        about: vec!["boiler".into()],
        with: None,
    });
    let waiting = std::time::Instant::now();
    let received = dad
        .artifacts("Mum's letter on Dad's desktop", |artifacts| {
            artifacts.iter().any(|a| a.title == "Family letter")
        })
        .await;
    let letter = waiting.elapsed();
    let bytes = received
        .iter()
        .find(|a| a.title == "Family letter")
        .map_or(0, |a| a.content.len());
    assert_eq!(bytes, 435_000, "the whole document arrived");
    let routes = dad.routes_seen(Duration::from_secs(45)).await;
    far_note(
        "joiner",
        &format!(
            "joined after {joined:?}; letter of {bytes} bytes after {letter:?}; routes {routes:?}"
        ),
    );
}
