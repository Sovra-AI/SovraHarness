//! Training on a computer that is in two groups.
//!
//! Dad is in Family with Mum and in Work with his boss, under another name in each. What
//! he trains with one of them, the other never hears of, whichever is on his screen.

use sovra_core::group::{GroupId, Refusal};
use sovra_core::training::{LibraryModel, ModelCard, ModelId, RunGroup, TrainingBase};

use super::training_together::Trainer;
use super::*;

pub(super) struct TwoGroups {
    _dir: tempfile::TempDir,
    net: Arc<Network>,
    pub(super) mum: Trainer,
    pub(super) dad: Trainer,
    pub(super) boss: Trainer,
    pub(super) family: GroupId,
    pub(super) work: GroupId,
}

impl TwoGroups {
    /// Work is on Dad's screen, because he joined it last. Nobody has turned "Help the
    /// group train" on.
    pub(super) async fn start(n: u8) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let net = Arc::new(Network::default());
        let open = |n: u8| Trainer::new(&net, n, dir.path());
        let (mum, dad, boss) = (open(n), open(n + 1), open(n + 2));
        let mut joined = Vec::new();
        for (owner, group, name, dads_name, dads_computer) in [
            (&mum, "Family", "Mum", "Dad", "Desktop"),
            (&boss, "Work", "Boss", "David", "Office PC"),
        ] {
            owner.send(GroupCommand::Create {
                name: group.into(),
                your_name: name.into(),
                computer_name: format!("{name}'s computer"),
            });
            owner.roster(|state| state.name == group).await;
            owner.send(GroupCommand::InvitePerson {
                name: dads_name.into(),
                role: Role::Member,
            });
            dad.send(GroupCommand::Join {
                link: owner.link().await,
                computer_name: dads_computer.into(),
            });
            owner.roster(|state| state.admits(&dad.device)).await;
            joined.push(dad.roster(|state| state.name == group).await.group);
        }
        Self {
            _dir: dir,
            net,
            mum,
            dad,
            boss,
            family: joined[0],
            work: joined[1],
        }
    }

    async fn dad_looks_at(&self, group: GroupId) {
        self.dad.send(GroupCommand::Switch { group });
        self.dad
            .groups(|groups| groups.iter().any(|one| one.group == group && one.shown))
            .await;
    }

    async fn dad_starts_with(&self, group: GroupId) {
        self.dad
            .train(TrainingCommand::Start(Box::new(training_plan(Some(group)))));
        self.dad.training(|state| going_with(state, group)).await;
    }

    async fn ask(&self, from: &Trainer, group: GroupId, work: TrainingPeerRequest) -> PeerResponse {
        ask_training(&self.net, from.device, self.dad.device, group, work)
            .await
            .expect("delivered")
    }

    /// One round for Dad's run from a computer of `group`.
    async fn gives_a_round(&self, from: &Trainer, group: GroupId) {
        let assigned = self.ask(from, group, TrainingPeerRequest::Work).await;
        let PeerResponse::Training {
            work: TrainingPeerResponse::Assigned(task),
        } = assigned
        else {
            panic!("expected a work packet, got {assigned:?}");
        };
        let result = TrainingPeerRequest::Submit(Box::new(zero_result(&task)));
        let accepted = self.ask(from, group, result).await;
        assert!(
            matches!(
                accepted,
                PeerResponse::Training {
                    work: TrainingPeerResponse::Accepted(_)
                }
            ),
            "{accepted:?}"
        );
    }

    /// What Dad's run says and gives to a computer of his other group, whichever group
    /// that computer names.
    async fn tells_nothing_to(&self, outsider: &Trainer, own: GroupId) {
        let other = if own == self.work {
            self.family
        } else {
            self.work
        };
        for request in [TrainingPeerRequest::Status, TrainingPeerRequest::Work] {
            let answer = self.ask(outsider, own, request.clone()).await;
            assert!(unavailable(&answer), "{request:?}: {answer:?}");
            let answer = self.ask(outsider, other, request).await;
            assert!(
                matches!(refusal(answer), Refusal::NotAMember | Refusal::WrongGroup),
                "it is not in that group"
            );
        }
    }

    async fn offered_to(&self, from: &Trainer, group: GroupId) -> Vec<ModelCard> {
        let request = TrainingPeerRequest::Offers { have: Vec::new() };
        match self.ask(from, group, request).await {
            PeerResponse::Training {
                work: TrainingPeerResponse::Offered(cards),
            } => cards,
            other => panic!("expected offers, got {other:?}"),
        }
    }

    /// Dad presses Finish now.
    async fn dad_finishes(&self) -> LibraryModel {
        self.dad.train(TrainingCommand::Stop);
        let done = self
            .dad
            .training(|state| state.phase == TrainingPhase::Complete && !state.models.is_empty())
            .await;
        assert_eq!((done.error, done.sharing), (None, None));
        done.models[0].clone()
    }

    async fn dad_restarts(self) -> Self {
        let dad = self.dad.restart(&self.net).await;
        Self { dad, ..self }
    }
}

fn going_with(state: &TrainingState, group: GroupId) -> bool {
    state.phase == TrainingPhase::Running && state.sharing == Some(group)
}

fn with_family(two: &TwoGroups) -> RunGroup {
    RunGroup::With {
        id: two.family,
        name: "Family".into(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_goes_to_the_group_that_was_chosen_whatever_is_on_screen() {
    let two = TwoGroups::start(151).await;
    // Work is on the screen. Dad chose Family.
    two.dad_starts_with(two.family).await;
    two.tells_nothing_to(&two.boss, two.work).await;
    two.gives_a_round(&two.mum, two.family).await;
    for shown in [two.family, two.work] {
        two.dad_looks_at(shown).await;
        two.dad.train(TrainingCommand::Load);
        let state = two.dad.training(|state| state.groups.len() == 2).await;
        assert!(going_with(&state, two.family));
        assert_eq!(state.run_group, with_family(&two));
        two.tells_nothing_to(&two.boss, two.work).await;
        two.gives_a_round(&two.mum, two.family).await;
    }

    // So does the model, with the name that Dad has in the family.
    let model = two.dad_finishes().await;
    assert_eq!(model.card.group, Some(two.family));
    let offered = two.offered_to(&two.mum, two.family).await;
    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0].trained_by, "Dad · Desktop");
    assert_eq!(two.offered_to(&two.boss, two.work).await, []);
    let fetch = TrainingPeerRequest::FetchModel {
        model: model.card.id,
        offset: 0,
    };
    assert!(unavailable(&two.ask(&two.boss, two.work, fetch).await));
    two.mum.has_model(model.card.id).await;
    assert_eq!(two.boss.model_files(), 0);
    assert_eq!(two.boss.engine.learned(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_goes_on_with_its_group_after_a_restart() {
    let two = TwoGroups::start(154).await;
    two.dad_starts_with(two.family).await;
    two.gives_a_round(&two.mum, two.family).await;
    let two = two.dad_restarts().await;
    two.dad.train(TrainingCommand::Load);
    let reopened = two
        .dad
        .training(|state| state.phase == TrainingPhase::Paused && state.groups.len() == 2)
        .await;
    // Nothing goes out until Dad presses Resume, and the page says with whom.
    assert_eq!(reopened.sharing, None);
    assert_eq!(reopened.run_group, with_family(&two));
    let waiting = two
        .ask(&two.mum, two.family, TrainingPeerRequest::Work)
        .await;
    assert!(unavailable(&waiting), "{waiting:?}");
    two.dad_looks_at(two.work).await;

    two.dad.train(TrainingCommand::Resume);
    two.dad
        .training(|state| going_with(state, two.family))
        .await;
    two.tells_nothing_to(&two.boss, two.work).await;
    two.gives_a_round(&two.mum, two.family).await;
    // Helping somebody does not make a paused run forget its group.
    two.dad.train(TrainingCommand::Pause);
    two.dad
        .training(|state| state.phase == TrainingPhase::Paused)
        .await;
    two.dad.train(TrainingCommand::Help {
        group: two.work,
        device: two.boss.device,
    });
    let helping = two.dad.training(|state| state.helping.is_some()).await;
    assert_eq!(helping.helping.expect("helping").group, two.work);
    assert_eq!(
        (helping.sharing, helping.run_group),
        (None, with_family(&two))
    );
    two.dad.train(TrainingCommand::StopHelping);
    two.dad
        .training(|state| (state.helping.as_ref()).is_some_and(|help| !help.phase.active()))
        .await;
    two.dad.train(TrainingCommand::Resume);
    two.dad
        .training(|state| going_with(state, two.family))
        .await;

    let model = two.dad_finishes().await;
    assert_eq!(model.card.group, Some(two.family));
    assert_eq!(two.offered_to(&two.boss, two.work).await, []);
}

/// Work stays, and is the only group then. It is still not the group of this run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_whose_group_was_left_goes_on_with_nobody_and_says_so() {
    let two = TwoGroups::start(157).await;
    let left = RunGroup::Left {
        name: "Family".into(),
    };
    two.dad_starts_with(two.family).await;
    two.gives_a_round(&two.mum, two.family).await;
    two.dad_looks_at(two.family).await;
    two.dad.send(in_group(two.family, GroupCommand::Leave));
    let alone = two.dad.training(|state| state.run_group == left).await;
    assert_eq!(
        (alone.phase, alone.sharing),
        (TrainingPhase::Running, None),
        "it goes on here"
    );
    two.tells_nothing_to(&two.boss, two.work).await;

    let two = two.dad_restarts().await;
    two.dad
        .training(|state| state.phase == TrainingPhase::Paused && state.run_group == left)
        .await;
    two.dad.train(TrainingCommand::Resume);
    let resumed = two
        .dad
        .training(|state| state.phase == TrainingPhase::Running)
        .await;
    assert_eq!((resumed.sharing, resumed.run_group), (None, left));
    two.tells_nothing_to(&two.boss, two.work).await;
    let model = two.dad_finishes().await;
    assert_eq!(model.card.group, None);
    assert_eq!(two.offered_to(&two.boss, two.work).await, []);
}

/// Dad was removed while his computer was off. He sees it before he presses Resume.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_run_says_that_its_group_is_gone_before_it_goes_on() {
    let two = TwoGroups::start(160).await;
    two.dad_starts_with(two.family).await;
    let two = two.dad_restarts().await;
    two.dad
        .training(|state| {
            state.phase == TrainingPhase::Paused && state.run_group == with_family(&two)
        })
        .await;
    two.mum.send(GroupCommand::Load);
    let roster = two.mum.roster(|state| state.admits(&two.dad.device)).await;
    let person = roster.owner_of(&two.dad.device).expect("member").person;
    two.mum.send(GroupCommand::RemovePerson { person });
    let gone = two
        .dad
        .training(|state| matches!(state.run_group, RunGroup::Left { .. }))
        .await;
    assert_eq!(gone.phase, TrainingPhase::Paused);
    two.dad.train(TrainingCommand::Resume);
    let resumed = two
        .dad
        .training(|state| state.phase == TrainingPhase::Running)
        .await;
    assert_eq!(resumed.sharing, None);
}

/// What an earlier Sovra saved says that a run was with a group, and not with which.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unfinished_run_of_an_earlier_sovra_goes_on_with_nobody() {
    let two = TwoGroups::start(163).await;
    two.dad_starts_with(two.family).await;
    two.gives_a_round(&two.mum, two.family).await;
    two.dad.train(TrainingCommand::Pause);
    two.dad
        .training(|state| state.phase == TrainingPhase::Paused)
        .await;
    let directory = two.dad.directory.clone();
    let dad = (two.dad)
        .restart_after(&two.net, || {
            let notes = std::fs::read_dir(&directory)
                .expect("training folder")
                .flatten()
                .map(|entry| entry.path())
                .find(|path| path.to_string_lossy().ends_with(".notes.json"))
                .expect("notes beside the run");
            let saved = std::fs::read(&notes).expect("notes");
            let mut saved: serde_json::Value = serde_json::from_slice(&saved).expect("json");
            let noted = saved.as_object_mut().expect("an object").remove("group");
            assert!(noted.is_some(), "the group stands beside the run");
            std::fs::write(&notes, saved.to_string()).expect("written");
        })
        .await;
    let two = TwoGroups { dad, ..two };
    let reopened = two
        .dad
        .training(|state| state.phase == TrainingPhase::Paused)
        .await;
    assert!(reopened.plan.expect("its plan").with_group);
    assert_eq!(reopened.run_group, RunGroup::Unknown);
    two.dad.train(TrainingCommand::Resume);
    let resumed = two
        .dad
        .training(|state| state.phase == TrainingPhase::Running)
        .await;
    assert_eq!(
        (resumed.sharing, resumed.run_group),
        (None, RunGroup::Unknown)
    );
    two.tells_nothing_to(&two.boss, two.work).await;
    let asked = two
        .ask(&two.mum, two.family, TrainingPeerRequest::Work)
        .await;
    assert!(unavailable(&asked), "{asked:?}");
    let model = two.dad_finishes().await;
    assert_eq!(model.card.group, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn carrying_on_without_the_group_stays_so_after_a_restart() {
    let two = TwoGroups::start(166).await;
    two.dad_starts_with(two.family).await;
    two.gives_a_round(&two.mum, two.family).await;
    two.dad.train(TrainingCommand::StopSharing);
    two.dad
        .training(|state| state.run_group == RunGroup::Alone && state.sharing.is_none())
        .await;
    let two = two.dad_restarts().await;
    two.dad
        .training(|state| state.phase == TrainingPhase::Paused)
        .await;
    two.dad.train(TrainingCommand::Resume);
    let resumed = two
        .dad
        .training(|state| state.phase == TrainingPhase::Running)
        .await;
    assert_eq!(
        (resumed.sharing, resumed.run_group),
        (None, RunGroup::Alone)
    );
    let asked = two
        .ask(&two.mum, two.family, TrainingPeerRequest::Work)
        .await;
    assert!(unavailable(&asked), "{asked:?}");
    assert_eq!(two.dad_finishes().await.card.group, None);
}

/// "Help the group train" is each group's own switch. Both of Dad's groups train.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_helps_only_in_the_group_it_is_switched_on_for() {
    let two = TwoGroups::start(169).await;
    let help_in = |group, on| {
        two.dad.send(GroupCommand::In {
            group,
            command: Box::new(GroupCommand::SetTrainingHelp(on)),
        });
    };
    for (owner, group) in [(&two.mum, two.family), (&two.boss, two.work)] {
        owner.train(TrainingCommand::Start(Box::new(training_plan(Some(group)))));
        owner.training(|state| going_with(state, group)).await;
    }
    help_in(two.work, true);
    let helping = two
        .dad
        .training(|state| (state.helping.as_ref()).is_some_and(|help| help.accepted_rounds >= 2))
        .await;
    let help = helping.helping.expect("helping");
    assert_eq!((help.group, help.peer.device), (two.work, two.boss.device));
    assert_eq!(two.mum.engine.assigned(), 0, "Family was not helped");

    // The switch of Family is no permission to go on in Work.
    help_in(two.family, true);
    help_in(two.work, false);
    let moved = two
        .dad
        .training(|state| {
            (state.helping.as_ref())
                .is_some_and(|help| help.group == two.family && help.accepted_rounds >= 1)
        })
        .await;
    assert_eq!(moved.helping.expect("helping").peer.device, two.mum.device);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let given = two.boss.engine.assigned();
    tokio::time::sleep(Duration::from_millis(3600)).await;
    assert_eq!(two.boss.engine.assigned(), given, "Work gets no more help");
}

/// Writes down what a computer is asked about training, and answers as usual.
struct Listener {
    real: Arc<dyn PeerHandler>,
    heard: Arc<Mutex<Vec<(GroupId, TrainingPeerRequest)>>>,
}

#[async_trait::async_trait]
impl PeerHandler for Listener {
    async fn handle(&self, from: DeviceId, request: PeerRequest) -> PeerResponse {
        if let PeerRequest::Training { group, work } = &request {
            self.heard
                .lock()
                .expect("heard")
                .push((*group, work.clone()));
        }
        self.real.handle(from, request).await
    }
}

impl TwoGroups {
    /// From now on, what `who` is asked about training.
    fn listen_at(&self, who: &Trainer) -> Arc<Mutex<Vec<(GroupId, TrainingPeerRequest)>>> {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let mut handlers = self.net.handlers.lock().expect("handlers");
        let real = handlers.get(&who.device).cloned().expect("listening");
        handlers.insert(
            who.device,
            Arc::new(Listener {
                real,
                heard: heard.clone(),
            }),
        );
        heard
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_is_not_told_which_models_of_another_group_are_here() {
    let two = TwoGroups::start(172).await;
    // Mum's model arrives at Dad's computer.
    two.mum
        .train(TrainingCommand::Start(Box::new(training_plan(Some(
            two.family,
        )))));
    two.mum
        .training(|state| going_with(state, two.family))
        .await;
    two.dad.train(TrainingCommand::Help {
        group: two.family,
        device: two.mum.device,
    });
    two.dad
        .training(|state| (state.helping.as_ref()).is_some_and(|help| help.accepted_rounds >= 1))
        .await;
    two.mum.train(TrainingCommand::Stop);
    let model = two
        .mum
        .training(|state| state.phase == TrainingPhase::Complete && !state.models.is_empty())
        .await
        .models[0]
        .clone();
    let id = model.card.id;
    two.dad.has_model(id).await;
    two.dad.train(TrainingCommand::StopHelping);
    two.dad
        .training(|state| (state.helping.as_ref()).is_some_and(|help| !help.phase.active()))
        .await;

    let (at_boss, at_mum) = (two.listen_at(&two.boss), two.listen_at(&two.mum));
    let asked_for = |heard: &Mutex<Vec<(GroupId, TrainingPeerRequest)>>| {
        let heard = heard.lock().expect("heard");
        (heard.iter())
            .filter_map(|(_, request)| match request {
                TrainingPeerRequest::Offers { have } => Some(have.clone()),
                _ => None,
            })
            .collect::<Vec<Vec<ModelId>>>()
    };
    // Dad opens Training: his computer asks both groups what they offer.
    two.dad.train(TrainingCommand::Load);
    tokio::time::timeout(WAIT, async {
        while asked_for(&at_boss).is_empty() || asked_for(&at_mum).is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("both groups were asked");
    assert!(asked_for(&at_mum).iter().all(|have| *have == [id]));
    for have in asked_for(&at_boss) {
        assert_eq!(have, [], "Work heard of a Family model");
    }

    // Somebody at Work offers that very model. Dad's computer does not say it has it.
    let mut card = model.card.clone();
    card.group = Some(two.work);
    let announce = TrainingPeerRequest::Announce { models: vec![card] };
    two.ask(&two.boss, two.work, announce).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let said = at_boss.lock().expect("heard").clone();
    assert!(
        !(said.iter()).any(|(_, request)| matches!(
            request,
            TrainingPeerRequest::Received { .. } | TrainingPeerRequest::FetchModel { .. }
        )),
        "{said:?}"
    );

    // What the family gave him goes no further, not even inside another model.
    let mut onward = training_plan(Some(two.work));
    onward.base = TrainingBase::Continue(id);
    two.dad.train(TrainingCommand::Start(Box::new(onward)));
    let refused = two.dad.training(|state| state.error.is_some()).await;
    assert!(
        (refused.error.as_deref()).is_some_and(|why| why.contains("words of another group")),
        "{:?}",
        refused.error
    );
    assert_eq!(
        (refused.phase, refused.sharing),
        (TrainingPhase::Ready, None)
    );
    two.dad.train(TrainingCommand::Share {
        model: id,
        group: two.work,
    });
    let refused = two.dad.training(|state| state.error.is_some()).await;
    assert!(
        (refused.error.as_deref()).is_some_and(|why| why.contains("trained on this computer")),
        "{:?}",
        refused.error
    );
    assert_eq!(two.offered_to(&two.boss, two.work).await, []);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_model_goes_to_the_group_that_was_chosen_and_to_no_other() {
    let two = TwoGroups::start(175).await;
    // A model of Dad's own that he keeps to himself.
    two.dad_starts_with(two.family).await;
    two.gives_a_round(&two.mum, two.family).await;
    two.dad.train(TrainingCommand::StopSharing);
    let model = two.dad_finishes().await;
    let id = model.card.id;
    assert_eq!(model.card.group, None);
    assert_eq!(two.offered_to(&two.boss, two.work).await, []);

    // Work is on the screen. Dad chose Family.
    two.dad.train(TrainingCommand::Share {
        model: id,
        group: two.family,
    });
    two.mum.has_model(id).await;
    assert_eq!(two.offered_to(&two.boss, two.work).await, []);
    let refused = |group| TrainingCommand::Share { model: id, group };
    two.dad.train(refused(two.work));
    let said = two.dad.training(|state| state.error.is_some()).await;
    assert_eq!(
        said.error.as_deref(),
        Some("My Small model is already shared with Family. A model is shared with one group.")
    );
    assert_eq!(said.model(id).expect("kept").card.group, Some(two.family));
    // A group that Dad is not in.
    two.dad.train(refused(GroupId([9; 32])));
    let said = two.dad.training(|state| state.error.is_some()).await;
    assert!(said.error.expect("why").contains("not in that group"));
    assert_eq!(two.boss.model_files(), 0);

    // Dad leaves the family. Now he can give his model to the people at work.
    two.dad_looks_at(two.family).await;
    two.dad.send(in_group(two.family, GroupCommand::Leave));
    two.dad
        .groups(|groups| groups.len() == 1 && groups[0].group == two.work)
        .await;
    two.dad.train(refused(two.work));
    two.boss.has_model(id).await;
}
