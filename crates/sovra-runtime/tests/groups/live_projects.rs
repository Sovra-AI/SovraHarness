//! A live project's changes reach the group it is shared with, and no other.
//!
//! Dad's computer is in Family and the boss's is in Work. Both groups hold a
//! project with the same name-id, and Mum's computer is in both groups.

use std::path::Path;

use sovra_core::group::{GroupId, LiveProjectState, Space};
use sovra_core::projects::{
    BoardAction, BoardColumn, MeetingDraft, Project, ProjectCommand, ProjectEvent,
};

use super::*;

const GARDEN: &str = "garden";

/// A computer that can keep projects, which the other fixtures leave out.
fn start(net: &Arc<Network>, n: u8, root: &Path) -> Computer {
    let device = DeviceId([n; 32]);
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
            }),
            projects: Some(root.join(format!("projects-{n}"))),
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

    async fn live(&self, pred: impl Fn(&LiveProjectState) -> bool) -> LiveProjectState {
        self.wait(|event| match event {
            GroupEvent::LiveProjects(projects) => projects.into_iter().find(|p| pred(p)),
            _ => None,
        })
        .await
    }

    /// Presses Join until the project has arrived on this computer.
    async fn join_garden(&self, group: GroupId) -> Project {
        tokio::time::timeout(WAIT, async {
            loop {
                self.send(GroupCommand::JoinLiveProject {
                    group,
                    project_uid: GARDEN.into(),
                });
                loop {
                    match self.events.recv().await.expect("runtime running") {
                        Event::Projects(ProjectEvent::Changed(project))
                            if project.joined.is_some() =>
                        {
                            return *project;
                        }
                        Event::Group(event) if matches!(*event, GroupEvent::Problem(_)) => break,
                        _ => {}
                    }
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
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
    computer.send(GroupCommand::In {
        group,
        command: Box::new(GroupCommand::ShareProjectLive {
            project_id: GARDEN.into(),
            name: "Garden".into(),
            about: String::new(),
            space: Space::Group,
            request_id: None,
        }),
    });
}

async fn let_in(owner: &Computer, guest: &Computer, name: &str) {
    owner.send(invite(name));
    guest.send(GroupCommand::Join {
        link: owner.link().await,
        computer_name: "Laptop".into(),
    });
    guest.roster(|state| state.admits(&guest.device)).await;
    owner.roster(|state| state.admits(&guest.device)).await;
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
    dad.live(|live| live.about == "for the family").await;
    never_hears(&mum, &boss, work, "for the family").await;

    mum.project(ProjectCommand::SetAbout {
        id: work_copy.id,
        about: "for work".into(),
    });
    boss.live(|live| live.about == "for work").await;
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sharing_live_sends_no_meeting_and_no_archived_card_unless_chosen() {
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let dad = start(&net, 209, root.path());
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
    for (revision, title) in [(0, "Order seeds"), (1, "Old quarrel")] {
        dad.project(ProjectCommand::Board {
            id: GARDEN.into(),
            board_id: None,
            revision,
            action: BoardAction::Add {
                title: title.into(),
                details: String::new(),
                column: BoardColumn::ToDo,
            },
        });
    }
    dad.project(ProjectCommand::Board {
        id: GARDEN.into(),
        board_id: None,
        revision: 2,
        action: BoardAction::Archive { id: 2 },
    });
    dad.project(ProjectCommand::SaveMeeting {
        id: GARDEN.into(),
        meeting: MeetingDraft {
            id: "m1".into(),
            revision: 0,
            title: "Money talk".into(),
            notes: "We are short this month.".into(),
            add_actions: false,
            board_id: None,
        },
    });
    dad.project_event(|event| match event {
        ProjectEvent::MeetingSaved { .. } => Some(()),
        ProjectEvent::MeetingSaveFailed { message, .. } => panic!("{message}"),
        _ => None,
    })
    .await;

    share_garden(&dad, family);
    let live = dad.live(|live| live.project_uid == GARDEN).await;
    let titles: Vec<_> = live
        .cards
        .values()
        .map(|card| card.title.as_str())
        .collect();
    assert_eq!(titles, ["Order seeds"], "an archived card was sent unasked");
    assert!(live.meetings.is_empty(), "meeting notes were sent unasked");
}
