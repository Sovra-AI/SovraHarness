//! A live project's changes reach the group it is shared with, and no other.
//!
//! Dad's computer is in Family and the boss's is in Work. Both groups hold a
//! project with the same name-id, and Mum's computer is in both groups.

use std::path::Path;

use sovra_core::Timestamp;
use sovra_core::group::{
    ContentHash, GroupId, GroupProblem, LiveProjectState, OpHash, ShareRequestId, Space,
};
use sovra_core::projects::{
    BoardAction, BoardColumn, JoinedProject, LiveChoice, LiveItem, MeetingDraft, PROJECT_RECORD,
    Project, ProjectBook, ProjectCommand, ProjectEvent, SharedPlace,
};
use sovra_core::records::RecordRow;
use sovra_core::teams::TeamMember;
use sovra_core::{
    Episode, EpisodeId, FactId, MemoryCandidate, MemoryClaim, MemoryError, MemoryExtractedChunk,
    MemoryInput, MemoryJob, MemoryPolicy, MemoryStore as RecordStore, NewEpisode, NewFact,
    RecallQuery, RecalledFact,
};

use super::*;

#[path = "live_projects/whose_words.rs"]
mod whose_words;

const GARDEN: &str = "garden";

/// A computer that can keep projects, which the other fixtures leave out.
fn start(net: &Arc<Network>, n: u8, root: &Path) -> Computer {
    start_with(net, n, root, None)
}

fn start_with(net: &Arc<Network>, n: u8, root: &Path, records: Option<Arc<Records>>) -> Computer {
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
    let store = Arc::new(MemoryStore::default());
    let more = Arc::new(MemoryStores::default());
    let client = sovra_runtime::start_with_services(
        "live-projects-test",
        AgentConfig::default(),
        RuntimeServices {
            groups: Some(GroupServices {
                transport: Box::new(move |_relay| {
                    let transport = transport.clone();
                    Box::pin(async move { Ok(transport) })
                }),
                store: store.clone(),
                qr: None,
                helper_model: None,
                more: Some(more.clone()),
                network: None,
                blobs_dir: None,
                downloads: Some(downloads.path().to_path_buf()),
            }),
            projects: Some(root.join(format!("projects-{n}"))),
            memory: records.map(|records| -> sovra_runtime::MemoryFactory {
                Box::new(move || Box::pin(async move { Ok(records as Arc<dyn RecordStore>) }))
            }),
            ..RuntimeServices::default()
        },
    )
    .expect("runtime starts");
    let events = client.events();
    Computer {
        device,
        client,
        events,
        store,
        more,
        memberships: Mutex::default(),
        downloads,
    }
}

impl Computer {
    fn project(&self, command: ProjectCommand) {
        self.client
            .send(Command::Projects(command))
            .expect("runtime accepts commands");
    }

    async fn project_event<T>(&self, mut pred: impl FnMut(ProjectEvent) -> Option<T>) -> T {
        tokio::time::timeout(WAIT, async {
            loop {
                if let Event::Projects(event) = self.events.recv().await.expect("runtime running")
                    && let Some(found) = pred(event)
                {
                    return found;
                }
            }
        })
        .await
        .expect("expected project event in time")
    }

    /// The project as it is saved here, once it fits.
    async fn saved(&self, pred: impl Fn(&Project) -> bool) -> Project {
        self.project_event(|event| match event {
            ProjectEvent::Changed(project) if pred(&project) => Some(*project),
            ProjectEvent::Loaded(projects) => projects.into_iter().find(|p| pred(p)),
            _ => None,
        })
        .await
    }

    fn set_about(&self, id: &str, about: &str) {
        self.project(ProjectCommand::SetAbout {
            id: id.into(),
            about: about.into(),
        });
    }

    fn add_task(&self, id: &str, revision: u64, title: &str) {
        self.board(
            id,
            revision,
            BoardAction::Add {
                title: title.into(),
                details: String::new(),
                column: BoardColumn::ToDo,
            },
        );
    }

    fn board(&self, id: &str, revision: u64, action: BoardAction) {
        self.project(ProjectCommand::Board {
            id: id.into(),
            board_id: None,
            revision,
            action,
        });
    }

    /// A live project of the group on screen, once it fits. One that never does says
    /// which step waited for it and what was there last.
    #[track_caller]
    fn live<'a>(
        &'a self,
        pred: impl Fn(&LiveProjectState) -> bool + 'a,
    ) -> impl Future<Output = LiveProjectState> + 'a {
        let step = std::panic::Location::caller();
        async move {
            let mut last = Vec::new();
            let mut here = None;
            let mut said = Vec::new();
            let fits = async {
                loop {
                    match self.events.recv().await.expect("runtime running") {
                        Event::Group(event) => match *event {
                            GroupEvent::LiveProjects(projects) => {
                                last.clone_from(&projects);
                                if let Some(live) = projects.into_iter().find(|p| pred(p)) {
                                    return live;
                                }
                            }
                            GroupEvent::Problem(problem) => said.push(problem),
                            _ => {}
                        },
                        Event::Projects(ProjectEvent::Changed(project)) => {
                            here = Some(project.shared_places);
                        }
                        _ => {}
                    }
                }
            };
            let Ok(live) = tokio::time::timeout(WAIT, fits).await else {
                panic!("{step}: nothing fits.\nsaid {said:?}\nhere {here:#?}\nlast {last:#?}");
            };
            live
        }
    }

    async fn join_garden(&self, group: GroupId) -> Project {
        self.join_until(group, |_| true).await
    }

    /// Presses Join until the copy from this group is here and fits.
    async fn join_until(&self, group: GroupId, fits: impl Fn(&Project) -> bool) -> Project {
        let fits = |project: &Project| {
            project
                .shared_places
                .iter()
                .any(|place| place.group == group && place.project_uid == GARDEN && fits(project))
        };
        tokio::time::timeout(WAIT, async {
            loop {
                self.send(GroupCommand::JoinLiveProject {
                    group,
                    space: Space::Group,
                    project_uid: GARDEN.into(),
                });
                let arrives = self.saved(&fits);
                let soon = Duration::from_millis(300);
                if let Ok(project) = tokio::time::timeout(soon, arrives).await {
                    return project;
                }
            }
        })
        .await
        .expect("the live project is joined in time")
    }
}

/// Starts a group on a new computer and shares the garden there.
async fn owner(net: &Arc<Network>, n: u8, root: &Path, group: &str) -> (Computer, GroupId) {
    let computer = start(net, n, root);
    computer.send(GroupCommand::Create {
        name: group.into(),
        your_name: format!("{group} owner"),
        computer_name: "Desk".into(),
    });
    let id = computer.roster(|state| state.name == group).await.group;
    computer.project(ProjectCommand::Create {
        id: GARDEN.into(),
        name: "Garden".into(),
        chat: None,
    });
    share_garden(&computer, id);
    computer.live(|live| live.project_uid == GARDEN).await;
    (computer, id)
}

fn share_garden(computer: &Computer, group: GroupId) {
    share(computer, group, LiveChoice::default());
}

fn share(computer: &Computer, group: GroupId, choice: LiveChoice) {
    computer.send(GroupCommand::In {
        group,
        command: Box::new(live_share(choice, None)),
    });
}

fn live_share(choice: LiveChoice, request_id: Option<ShareRequestId>) -> GroupCommand {
    GroupCommand::ShareProjectLive {
        project_id: GARDEN.into(),
        space: Space::Group,
        choice,
        reviewed: None,
        request_id,
    }
}

async fn let_in(owner: &Computer, guest: &Computer, name: &str) -> GroupState {
    owner.send(invite(name));
    guest.send(GroupCommand::Join {
        link: owner.link().await,
        computer_name: "Laptop".into(),
    });
    guest.roster(|state| state.admits(&guest.device)).await;
    owner.roster(|state| state.admits(&guest.device)).await
}

/// The edit arrives at `right`. One that turns up at `wrong` fails at once, and says so.
async fn goes_to(right: &Computer, wrong: &Computer, about: &str) {
    tokio::select! {
        _ = right.live(|live| live.about == about) => {}
        _ = wrong.live(|live| live.about == about) => {
            panic!("“{about}” went to the wrong group");
        }
    }
}

/// A note sent after the edit arrives, and the edit never came before it.
async fn never_hears(mum: &Computer, other: &Computer, group: GroupId, secret: &str) {
    let marker = format!("after {secret}");
    mum.send(GroupCommand::In {
        group,
        command: Box::new(GroupCommand::Share {
            text: marker.clone(),
            about: Vec::new(),
            with: None,
        }),
    });
    other
        .wait(|event| match event {
            GroupEvent::LiveProjects(projects) => {
                assert!(
                    projects.iter().all(|live| live.about != secret),
                    "“{secret}” reached a group it was not for"
                );
                None
            }
            GroupEvent::Knowledge(details) => has(&details, &marker).then_some(()),
            _ => None,
        })
        .await;
}

async fn edits_stay_in_their_group(first_slot: u8, family_first: bool) {
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let (dad, family) = owner(&net, first_slot, root.path(), "Family").await;
    let (boss, work) = owner(&net, first_slot + 1, root.path(), "Work").await;
    let mum = start(&net, first_slot + 2, root.path());
    let (family_copy, work_copy) = if family_first {
        let_in(&dad, &mum, "Mum").await;
        let_in(&boss, &mum, "Mum").await;
        let one = mum.join_garden(family).await;
        (one, mum.join_garden(work).await)
    } else {
        let_in(&boss, &mum, "Mum").await;
        let_in(&dad, &mum, "Mum").await;
        let one = mum.join_garden(work).await;
        (mum.join_garden(family).await, one)
    };
    assert_ne!(family_copy.id, work_copy.id);

    mum.project(ProjectCommand::SetAbout {
        id: family_copy.id,
        about: "for the family".into(),
    });
    goes_to(&dad, &boss, "for the family").await;
    never_hears(&mum, &boss, work, "for the family").await;

    mum.project(ProjectCommand::SetAbout {
        id: work_copy.id,
        about: "for work".into(),
    });
    goes_to(&boss, &dad, "for work").await;
    never_hears(&mum, &dad, family, "for work").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_reaches_only_its_group_when_family_was_joined_first() {
    edits_stay_in_their_group(201, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_reaches_only_its_group_when_work_was_joined_first() {
    edits_stay_in_their_group(205, false).await;
}

/// Dad's garden: an open task, an archived one and a meeting. Nothing is shared yet.
async fn private_garden(net: &Arc<Network>, n: u8, root: &Path) -> (Computer, GroupId) {
    let dad = start(net, n, root);
    dad.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Dad".into(),
        computer_name: "Desk".into(),
    });
    let family = dad.roster(|state| state.name == "Family").await.group;
    dad.project(ProjectCommand::Create {
        id: GARDEN.into(),
        name: "Garden".into(),
        chat: None,
    });
    dad.add_task(GARDEN, 0, "Order seeds");
    dad.add_task(GARDEN, 1, "Old quarrel");
    dad.board(GARDEN, 2, BoardAction::Archive { id: 2 });
    save_meeting(&dad, 0, "We are short this month.").await;
    (dad, family)
}

fn send_meeting(computer: &Computer, revision: u64, notes: &str) {
    computer.project(ProjectCommand::SaveMeeting {
        id: GARDEN.into(),
        meeting: MeetingDraft {
            id: "m1".into(),
            revision,
            title: "Money talk".into(),
            notes: notes.into(),
            add_actions: false,
            board_id: None,
        },
    });
}

async fn save_meeting(computer: &Computer, revision: u64, notes: &str) {
    send_meeting(computer, revision, notes);
    computer
        .project_event(|event| match event {
            ProjectEvent::MeetingSaved { .. } => Some(()),
            ProjectEvent::MeetingSaveFailed { message, .. } => panic!("{message}"),
            _ => None,
        })
        .await;
}

fn titles(live: &LiveProjectState) -> Vec<&str> {
    live.cards
        .values()
        .map(|card| card.title.as_str())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sharing_live_sends_no_meeting_and_no_archived_card_unless_chosen() {
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let (dad, family) = private_garden(&net, 209, root.path()).await;

    share_garden(&dad, family);
    let live = dad.live(|live| live.project_uid == GARDEN).await;
    assert_eq!(
        titles(&live),
        ["Order seeds"],
        "an archived card was sent unasked"
    );
    assert!(live.meetings.is_empty(), "meeting notes were sent unasked");

    // Later changes keep to it. The task tells when the meeting would have been there.
    dad.saved(|project| !project.shared_places.is_empty()).await;
    save_meeting(&dad, 1, "We are shorter still.").await;
    dad.add_task(GARDEN, 3, "Dig a pond");
    let live = dad.live(|live| titles(live).contains(&"Dig a pond")).await;
    assert!(live.meetings.is_empty(), "a later meeting was sent unasked");
    // Archiving a task everyone has puts it away for everyone.
    dad.board(GARDEN, 4, BoardAction::Archive { id: 1 });
    let live = (dad.live(|live| live.cards.values().any(|card| card.archived))).await;
    let card = &live.cards["garden:card:1"];
    assert!(card.archived && card.title == "Order seeds");
    assert!(!titles(&live).contains(&"Old quarrel"));

    let everything = LiveChoice {
        meetings: true,
        archived: true,
    };
    share(&dad, family, everything);
    let live = dad.live(|live| !live.meetings.is_empty()).await;
    assert!(titles(&live).contains(&"Old quarrel"));
    // Without waiting for the receipt: the group may hear of it before that.
    send_meeting(&dad, 2, "All is well again.");
    dad.live(|live| (live.meetings.values()).any(|m| &*m.notes == "All is well again."))
        .await;
}

/// Waits for the answer to a share that must be refused, and returns why.
async fn refused(computer: &Computer, id: u64) -> String {
    computer
        .wait(|event| match event {
            GroupEvent::ShareFailed {
                request_id,
                problem: GroupProblem::Other(words),
                ..
            } if request_id == ShareRequestId(id) => Some(words),
            GroupEvent::Shared {
                request_id: Some(request),
                ..
            } => {
                assert_ne!(request, ShareRequestId(id), "it was sent");
                None
            }
            _ => None,
        })
        .await
}

/// A note sent after everything else arrives, and no live project but the group's own
/// garden, without a word of `secrets` in it, came before.
async fn holds_only_its_own(
    from: &Computer,
    other: &Computer,
    group: GroupId,
    secrets: &'static [&'static str],
) {
    from.send(GroupCommand::In {
        group,
        command: Box::new(GroupCommand::Share {
            text: "after all that".into(),
            about: Vec::new(),
            with: None,
        }),
    });
    other
        .wait(|event| match event {
            GroupEvent::LiveProjects(projects) => {
                for live in &projects {
                    assert_eq!(live.project_uid, GARDEN, "another project arrived");
                }
                let words = serde_json::to_string(&projects).expect("json");
                for secret in secrets {
                    assert!(!words.contains(secret), "“{secret}” arrived");
                }
                None
            }
            GroupEvent::Knowledge(details) => has(&details, "after all that").then_some(()),
            _ => None,
        })
        .await;
}

/// Mum has Dad's garden from Family. Her copy holds his words, so it cannot be shared
/// with Work, whatever she does to it: Work gets no project and none of his words.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_from_family_is_refused_for_work_before_anything_is_sent() {
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let (dad, family) = owner(&net, 237, root.path(), "Family").await;
    let (boss, work) = owner(&net, 238, root.path(), "Work").await;
    let mum = start(&net, 239, root.path());
    let_in(&dad, &mum, "Mum").await;
    let_in(&boss, &mum, "Mum").await;
    dad.set_about(GARDEN, "Dad's own words");
    dad.add_task(GARDEN, 0, "Dad's own task");
    let copy = mum
        .join_until(family, |copy| {
            copy.about == "Dad's own words" && !copy.board.cards.is_empty()
        })
        .await;

    let to_work = |id: u64| {
        mum.send(GroupCommand::In {
            group: work,
            command: Box::new(GroupCommand::ShareProjectLive {
                project_id: copy.id.clone(),
                space: Space::Group,
                choice: LiveChoice::default(),
                reviewed: None,
                request_id: Some(ShareRequestId(id)),
            }),
        });
    };
    to_work(1);
    assert!(refused(&mum, 1).await.contains("one group at most"));

    // Her own changes go to Family as before, and do not open the way to Work.
    mum.board(
        &copy.id,
        copy.board.revision,
        BoardAction::Move {
            id: copy.board.cards[0].id,
            column: BoardColumn::Done,
        },
    );
    mum.project(ProjectCommand::Rename {
        id: copy.id.clone(),
        name: "Garden 2027".into(),
    });
    dad.live(|live| live.name == "Garden 2027" && live.about == "Dad's own words")
        .await;
    to_work(2);
    assert!(refused(&mum, 2).await.contains("one group at most"));
    // Nor does ending the sharing: what Dad wrote is still in it.
    mum.project(ProjectCommand::StopSharing {
        id: copy.id.clone(),
        place: Some(Box::new(copy.shared_places[0].clone())),
    });
    mum.saved(|project| project.shared_places.is_empty()).await;
    to_work(3);
    assert!(refused(&mum, 3).await.contains("one group at most"));
    holds_only_its_own(&mum, &boss, work, &["Dad's own", "2027"]).await;
}

/// One project, and a share with each of two groups sent at the same moment.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn of_two_shares_at_once_only_the_first_group_gets_the_project() {
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let (dad, family) = owner(&net, 211, root.path(), "Family").await;
    let (boss, work) = owner(&net, 212, root.path(), "Work").await;
    let mum = start(&net, 213, root.path());
    let_in(&dad, &mum, "Mum").await;
    let_in(&boss, &mum, "Mum").await;
    mum.project(ProjectCommand::Create {
        id: "trip".into(),
        name: "Our trip".into(),
        chat: None,
    });
    for (group, id) in [(family, 1), (work, 2)] {
        mum.send(GroupCommand::In {
            group,
            command: Box::new(GroupCommand::ShareProjectLive {
                project_id: "trip".into(),
                space: Space::Group,
                choice: LiveChoice::default(),
                reviewed: None,
                request_id: Some(ShareRequestId(id)),
            }),
        });
    }
    assert!(refused(&mum, 2).await.contains("one group at most"));
    dad.live(|live| live.project_uid == "trip").await;
    holds_only_its_own(&mum, &boss, work, &["Our trip"]).await;
}

impl Computer {
    /// Shares the garden with just these people in this computer's only group.
    async fn share_with(&self, people: Space) {
        self.send(GroupCommand::ShareProjectLive {
            project_id: GARDEN.into(),
            space: people,
            choice: LiveChoice::default(),
            reviewed: None,
            request_id: None,
        });
        self.saved(|project| (project.shared_places.iter()).any(|place| place.space == people))
            .await;
    }

    /// Presses Join or Update for what `people` share, until the copy here fits.
    async fn bring(
        &self,
        group: GroupId,
        people: Space,
        fits: impl Fn(&Project) -> bool,
    ) -> Project {
        let here = |project: &Project| {
            (project.shared_places.iter()).any(|place| place.space == people) && fits(project)
        };
        tokio::time::timeout(WAIT, async {
            loop {
                self.send(GroupCommand::JoinLiveProject {
                    group,
                    space: people,
                    project_uid: GARDEN.into(),
                });
                let soon = Duration::from_millis(300);
                if let Ok(project) = tokio::time::timeout(soon, self.saved(&here)).await {
                    return project;
                }
            }
        })
        .await
        .expect("the live project is brought here in time")
    }
}

/// Mum shares her garden with Anna and, separately, with Bob. What Anna writes is for
/// Mum. It does not go on to Bob when Mum moves Anna's task or renames the project.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_anna_wrote_does_not_go_on_to_bob_with_another_change() {
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let (mum, family) = private_garden(&net, 245, root.path()).await;
    let (anna, bob) = (start(&net, 246, root.path()), start(&net, 247, root.path()));
    let_in(&mum, &anna, "Anna").await;
    let roster = let_in(&mum, &bob, "Bob").await;
    let person = |computer: &Computer| {
        (roster.owner_of(&computer.device))
            .expect("a member")
            .person
    };
    let with_anna = Space::pair(person(&mum), person(&anna));
    let with_bob = Space::pair(person(&mum), person(&bob));
    mum.share_with(with_anna).await;
    mum.share_with(with_bob).await;

    let annas = anna.bring(family, with_anna, |_| true).await;
    anna.set_about(&annas.id, "Anna's own words");
    anna.add_task(&annas.id, annas.board.revision, "Anna's own task");
    let brought = mum
        .bring(family, with_anna, |garden| {
            garden.about == "Anna's own words" && garden.board.cards.len() == 3
        })
        .await;
    assert_eq!(brought.id, GARDEN);

    let task = brought.board.cards[2].id;
    let moved = BoardAction::Move {
        id: task,
        column: BoardColumn::Done,
    };
    mum.board(GARDEN, brought.board.revision, moved);
    mum.project(ProjectCommand::Rename {
        id: GARDEN.into(),
        name: "Garden 2027".into(),
    });
    let there = bob
        .live(|live| live.space == with_bob && live.name == "Garden 2027")
        .await;
    assert_eq!(
        (there.about.as_str(), titles(&there)),
        ("", vec!["Order seeds"]),
        "what Anna wrote for Mum went on to Bob"
    );
    // Anna has it all, and a task Mum writes reaches both.
    (anna.live(|live| live.name == "Garden 2027" && live.about == "Anna's own words")).await;
    mum.add_task(GARDEN, brought.board.revision + 1, "Mum's own task");
    bob.live(|live| titles(live).contains(&"Mum's own task"))
        .await;
    anna.live(|live| titles(live).contains(&"Mum's own task"))
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_that_could_not_be_shared_says_so_and_goes_through_later() {
    use std::sync::atomic::Ordering;
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let (dad, _) = owner(&net, 215, root.path(), "Family").await;
    let mum = start(&net, 216, root.path());
    let_in(&dad, &mum, "Mum").await;

    dad.store.1.store(true, Ordering::SeqCst);
    dad.set_about(GARDEN, "Plant on Sunday");
    let failed = dad
        .saved(|project| {
            project
                .shared_places
                .iter()
                .any(|p| p.not_shared().is_some())
        })
        .await;
    assert_eq!(failed.about, "Plant on Sunday", "the change is kept here");
    assert!(failed.shared_places[0].waiting.contains(&LiveItem::About));

    dad.store.1.store(false, Ordering::SeqCst);
    dad.project(ProjectCommand::ShareWaiting);
    let shared = dad
        .saved(|project| project.shared_places.iter().all(|p| p.waiting.is_empty()))
        .await;
    assert_eq!(shared.shared_places[0].not_shared(), None);
    mum.live(|live| live.about == "Plant on Sunday").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_share_that_names_no_group_or_an_old_version_sends_nothing() {
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let (dad, family) = private_garden(&net, 218, root.path()).await;
    let (boss, _) = owner(&net, 219, root.path(), "Work").await;
    let_in(&boss, &dad, "Dad").await;
    dad.send(live_share(LiveChoice::default(), Some(ShareRequestId(1))));
    assert!(refused(&dad, 1).await.contains("Choose which group"));

    dad.send(GroupCommand::In {
        group: family,
        command: Box::new(GroupCommand::ShareProjectLive {
            project_id: GARDEN.into(),
            space: Space::Group,
            choice: LiveChoice::default(),
            reviewed: Some(1),
            request_id: Some(ShareRequestId(2)),
        }),
    });
    assert!(refused(&dad, 2).await.contains("just changed"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn changes_stay_here_once_sharing_ends_or_the_group_is_left() {
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let (dad, family) = owner(&net, 221, root.path(), "Family").await;
    let mum = start(&net, 222, root.path());
    let_in(&dad, &mum, "Mum").await;
    let copy = mum.join_garden(family).await;
    let place = copy.shared_places[0].clone();
    mum.project(ProjectCommand::StopSharing {
        id: copy.id.clone(),
        place: Some(Box::new(place)),
    });
    mum.set_about(&copy.id, "only Mum");
    never_hears(&mum, &dad, family, "only Mum").await;

    let again = mum.join_garden(family).await;
    assert_ne!(again.id, copy.id, "what Mum changed for herself is hers");
    mum.send(GroupCommand::In {
        group: family,
        command: Box::new(GroupCommand::Leave),
    });
    let left = mum
        .saved(|project| project.id == again.id && project.shared_places.is_empty())
        .await;
    assert_eq!(left.unplaced_uid(), None);
}

/// A copy of the garden as the version before places were written down saved it.
fn older_copy(group: GroupId) -> Project {
    let name = ContentHash::of(format!("{}:{GARDEN}", group.to_hex()).as_bytes()).to_hex();
    let id = format!("live-{}", &name[..20]);
    let mut book = ProjectBook::default();
    book.create(&id, "Garden", Timestamp(1)).expect("project");
    let joined = JoinedProject {
        shared: format!("live:{GARDEN}:{}", OpHash([9; 32]).to_hex()),
        by: "Owner".into(),
        note: "/gone/live.md".into(),
        written: String::new(),
    };
    book.set_joined(&id, Path::new("/gone"), joined, Timestamp(1))
        .expect("joined");
    let copy = book.as_one_change(&id, 0).expect("one change");
    let saved = serde_json::to_string(&copy).expect("json");
    assert!(!saved.contains("shared_places"), "older versions had none");
    copy
}

/// A one-time copy of Dad's holds his words in a note, and every chat in it reads them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_one_time_copy_is_for_the_group_it_came_from() {
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let (dad, family) = owner(&net, 181, root.path(), "Family").await;
    let (boss, work) = owner(&net, 182, root.path(), "Work").await;
    // This one was added before the group was written down.
    let records = Arc::new(Records::default());
    let mum = start_with(&net, 183, root.path(), Some(records.clone()));
    let_in(&dad, &mum, "Mum").await;
    let_in(&boss, &mum, "Mum").await;
    dad.send(GroupCommand::ShareArtifact {
        title: "Trip".into(),
        kind: sovra_core::artifacts::ArtifactKind::Project,
        language: sovra_core::projects::SHARED_PROJECT.into(),
        content: "# Trip, in Dad's own words".into(),
        new_version_of: None,
        local_id: "trip".into(),
        with: None,
        space: None,
        request_id: None,
    });
    mum.send(GroupCommand::Switch { group: family });
    let document = mum
        .wait(|event| match event {
            GroupEvent::Artifacts(all) => all.iter().find(|one| one.title == "Trip").cloned(),
            _ => None,
        })
        .await;

    let join = |id: &str, from: GroupId, shared: String| {
        mum.project(ProjectCommand::Join {
            id: id.into(),
            name: "Trip".into(),
            by: "Dad".into(),
            from: (from, Space::Group),
            shared,
            text: "# Trip, in Dad's own words".into(),
        });
    };
    let share = |project: &str, group: GroupId, id: u64| {
        mum.send(GroupCommand::In {
            group,
            command: Box::new(GroupCommand::ShareProjectLive {
                project_id: project.into(),
                space: Space::Group,
                choice: LiveChoice::default(),
                reviewed: None,
                request_id: Some(ShareRequestId(id)),
            }),
        });
    };
    join("trip", family, document.id.to_hex());
    let copy = mum.saved(|project| project.joined.is_some()).await;
    assert_eq!(copy.for_group, Some(family));
    share("trip", work, 1);
    assert!(refused(&mum, 1).await.contains("one group at most"));
    // Nor can a newer version from another group be put into it.
    join("trip", work, document.id.to_hex());
    let why = mum
        .project_event(|event| match event {
            ProjectEvent::Failed { message, .. } => Some(message),
            ProjectEvent::Changed(_) => panic!("it was changed"),
            _ => None,
        })
        .await;
    assert!(why.contains("one group at most"), "{why}");
    share("trip", family, 2);
    dad.live(|live| live.name == "Trip").await;
    holds_only_its_own(&mum, &boss, work, &["Trip", "Dad's own"]).await;
}

/// Added by a version that did not write down the group of a one-time copy. The group is
/// the one that has the document. When none has it, the copy is for none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_one_time_copy_finds_its_group_or_is_for_none() {
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let (dad, family) = owner(&net, 184, root.path(), "Family").await;
    let (boss, work) = owner(&net, 185, root.path(), "Work").await;
    dad.send(GroupCommand::ShareArtifact {
        title: "Trip".into(),
        kind: sovra_core::artifacts::ArtifactKind::Project,
        language: sovra_core::projects::SHARED_PROJECT.into(),
        content: "# Trip, in Dad's own words".into(),
        new_version_of: None,
        local_id: "trip".into(),
        with: None,
        space: None,
        request_id: None,
    });
    let document = dad
        .wait(|event| match event {
            GroupEvent::Artifacts(all) => all.iter().find(|one| one.title == "Trip").cloned(),
            _ => None,
        })
        .await;
    let records = Arc::new(Records::default());
    for (id, shared) in [("trip", document.id), ("lost", OpHash([9; 32]))] {
        let mut book = ProjectBook::default();
        book.create(id, "Trip", Timestamp(1)).expect("project");
        let joined = JoinedProject {
            shared: shared.to_hex(),
            by: "Dad".into(),
            note: "/gone/trip.md".into(),
            written: String::new(),
        };
        (book.set_joined(id, Path::new("/gone"), joined, Timestamp(1))).expect("joined");
        records.keep(
            (book.as_one_change(id, 0).expect("one change"))
                .row()
                .expect("row"),
        );
    }
    let mum = start_with(&net, 186, root.path(), Some(records.clone()));
    mum.project(ProjectCommand::Load);
    let_in(&boss, &mum, "Mum").await;
    let_in(&dad, &mum, "Mum").await;
    mum.send(GroupCommand::Switch { group: family });
    mum.wait(|event| match event {
        GroupEvent::Artifacts(all) => all.iter().any(|one| one.title == "Trip").then_some(()),
        _ => None,
    })
    .await;
    let found = tokio::time::timeout(WAIT, async {
        loop {
            mum.project(ProjectCommand::ShareWaiting);
            tokio::time::sleep(Duration::from_millis(20)).await;
            if let Some(group) = records.project("trip").expect("saved").for_group {
                return group;
            }
        }
    })
    .await
    .expect("its group is found");
    assert_eq!(found, family);
    assert_eq!(records.project("lost").expect("saved").for_group, None);

    for (project, group, id) in [("trip", work, 1), ("lost", work, 2), ("lost", family, 3)] {
        mum.send(GroupCommand::In {
            group,
            command: Box::new(GroupCommand::ShareProjectLive {
                project_id: project.into(),
                space: Space::Group,
                choice: LiveChoice::default(),
                reviewed: None,
                request_id: Some(ShareRequestId(id)),
            }),
        });
        let why = refused(&mum, id).await;
        let expected = if project == "trip" {
            "one group at most"
        } else {
            "can't tell which group"
        };
        assert!(why.contains(expected), "{project}: {why}");
    }
    holds_only_its_own(&mum, &boss, work, &["Trip"]).await;
}

/// Saved by a version that let one project be in two groups: neither gets anything more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_saved_project_in_two_groups_sends_nothing_to_either() {
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let (dad, family) = owner(&net, 187, root.path(), "Family").await;
    let (boss, work) = owner(&net, 188, root.path(), "Work").await;
    let mut book = ProjectBook::default();
    book.create("house", "House", Timestamp(1)).expect("made");
    let mut saved = book.get("house").expect("made").clone();
    for group in [family, work] {
        let mut place = SharedPlace::new(group, Space::Group, GARDEN);
        place.waiting.insert(LiveItem::About);
        saved.shared_places.push(place);
    }
    saved.about = "words of both".into();
    let records = Arc::new(Records::default());
    records.keep(saved.row().expect("row"));
    let mum = start_with(&net, 189, root.path(), Some(records.clone()));
    let_in(&dad, &mum, "Mum").await;
    let_in(&boss, &mum, "Mum").await;
    mum.project(ProjectCommand::Load);
    mum.set_about("house", "more words of both");
    mum.saved(|project| project.about == "more words of both")
        .await;
    for (group, id) in [(family, 1), (work, 2)] {
        mum.send(GroupCommand::In {
            group,
            command: Box::new(GroupCommand::ShareProjectLive {
                project_id: "house".into(),
                space: Space::Group,
                choice: LiveChoice::default(),
                reviewed: None,
                request_id: Some(ShareRequestId(id)),
            }),
        });
        assert!(refused(&mum, id).await.contains("two of your groups"));
    }
    for (other, group) in [(&dad, family), (&boss, work)] {
        holds_only_its_own(&mum, other, group, &["words of both", "House"]).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_copy_goes_to_exactly_its_own_group() {
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let (dad, family) = owner(&net, 224, root.path(), "Family").await;
    let (boss, work) = owner(&net, 225, root.path(), "Work").await;
    let (of_family, of_work) = (older_copy(family), older_copy(work));
    let records = Arc::new(Records::default());
    for copy in [&of_family, &of_work] {
        records.keep(copy.row().expect("row"));
    }
    let mum = start_with(&net, 226, root.path(), Some(records.clone()));
    mum.project(ProjectCommand::Load);
    mum.project_event(|event| {
        matches!(event, ProjectEvent::Loaded(all) if all.len() == 2).then_some(())
    })
    .await;

    // Only Work is here. It holds a garden too, and it is not the one meant.
    let_in(&boss, &mum, "Mum").await;
    mum.set_about(&of_family.id, "for the family");
    let waits = mum
        .saved(|project| project.id == of_family.id && !project.unplaced.is_empty())
        .await;
    assert_eq!(waits.shared_places, []);
    never_hears(&mum, &boss, work, "for the family").await;

    let_in(&dad, &mum, "Mum").await;
    dad.live(|live| live.about == "for the family").await;
    mum.set_about(&of_work.id, "for work");
    boss.live(|live| live.about == "for work").await;
    never_hears(&mum, &dad, family, "for work").await;
    let place = |id: &str| {
        let saved = records.project(id).expect("saved");
        let [place] = saved.shared_places.as_slice() else {
            panic!("one place: {:?}", saved.shared_places);
        };
        (place.group, place.space, place.project_uid.clone())
    };
    assert_eq!(place(&of_family.id), (family, Space::Group, GARDEN.into()));
    assert_eq!(place(&of_work.id), (work, Space::Group, GARDEN.into()));
}

/// Keeps saved rows and takes only the next revision, as the real store does.
#[derive(Default)]
struct Records {
    rows: Mutex<BTreeMap<(String, String), (u64, String)>>,
    chats: Vec<sovra_core::ChatThread>,
    artifacts: Vec<sovra_core::artifacts::Artifact>,
}

impl Records {
    fn keep(&self, row: RecordRow) {
        let mut rows = self.rows.lock().expect("not poisoned");
        rows.insert((row.kind, row.id), (row.revision, row.record_json));
    }

    fn project(&self, id: &str) -> Option<Project> {
        let rows = self.rows.lock().expect("not poisoned");
        let (_, json) = rows.get(&(PROJECT_RECORD.to_owned(), id.to_owned()))?;
        Project::from_row(json).ok()
    }
}

fn unused<T>() -> Result<T, MemoryError> {
    Err(MemoryError::Backend("unused in this test".into()))
}

#[async_trait::async_trait]
impl RecordStore for Records {
    async fn health(&self) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn memory_policy(&self) -> Result<MemoryPolicy, MemoryError> {
        Ok(MemoryPolicy {
            enabled: false,
            generation: 0,
        })
    }
    async fn set_memory_enabled(&self, _: bool) -> Result<MemoryPolicy, MemoryError> {
        self.memory_policy().await
    }
    async fn enqueue_memory(&self, _: MemoryInput) -> Result<EpisodeId, MemoryError> {
        unused()
    }
    async fn claim_memory(&self, _: Timestamp) -> Result<Option<MemoryClaim>, MemoryError> {
        Ok(None)
    }
    async fn save_memory_extraction(
        &self,
        _: &MemoryClaim,
        _: &MemoryExtractedChunk,
        _: Timestamp,
    ) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn complete_memory(
        &self,
        _: &MemoryClaim,
        _: Vec<MemoryCandidate>,
        _: &str,
        _: Timestamp,
    ) -> Result<Vec<FactId>, MemoryError> {
        Ok(Vec::new())
    }
    async fn fail_memory(&self, _: &MemoryClaim, _: &str, _: Timestamp) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn memory_job(&self, _: &EpisodeId) -> Result<MemoryJob, MemoryError> {
        unused()
    }
    async fn record_episode(&self, _: NewEpisode) -> Result<EpisodeId, MemoryError> {
        unused()
    }
    async fn episode(&self, _: &EpisodeId) -> Result<Episode, MemoryError> {
        unused()
    }
    async fn recent_episodes(&self, _: &str, _: usize) -> Result<Vec<Episode>, MemoryError> {
        Ok(Vec::new())
    }
    async fn save_fact(&self, _: NewFact) -> Result<FactId, MemoryError> {
        unused()
    }
    async fn invalidate_fact(&self, _: &FactId, _: Timestamp) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn recall(&self, _: RecallQuery) -> Result<Vec<RecalledFact>, MemoryError> {
        Ok(Vec::new())
    }
    async fn list_chat_threads(
        &self,
        _: usize,
    ) -> Result<Vec<sovra_core::ChatThread>, MemoryError> {
        Ok(self.chats.clone())
    }
    async fn list_artifacts(&self) -> Result<Vec<sovra_core::artifacts::Artifact>, MemoryError> {
        Ok(self.artifacts.clone())
    }
    async fn load_team(&self) -> Result<Option<Vec<TeamMember>>, MemoryError> {
        Ok(None)
    }
    async fn save_team(&self, _: &[TeamMember]) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn record(&self, kind: &str, id: &str) -> Result<Option<String>, MemoryError> {
        let rows = self.rows.lock().expect("not poisoned");
        Ok((rows.get(&(kind.to_owned(), id.to_owned()))).map(|(_, json)| json.clone()))
    }
    async fn list_records(
        &self,
        kind: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<String>, MemoryError> {
        let rows = self.rows.lock().expect("not poisoned");
        Ok((rows.iter())
            .filter(|((known, _), _)| known == kind)
            .skip(offset)
            .take(limit)
            .map(|(_, (_, json))| json.clone())
            .collect())
    }
    async fn save_record(&self, row: &RecordRow, expected: u64) -> Result<(), MemoryError> {
        let known = (self.rows.lock().expect("not poisoned"))
            .get(&(row.kind.clone(), row.id.clone()))
            .map_or(0, |(revision, _)| *revision);
        if known != expected || row.revision != expected + 1 {
            return Err(MemoryError::Backend("This record changed.".into()));
        }
        self.keep(row.clone());
        Ok(())
    }
}
