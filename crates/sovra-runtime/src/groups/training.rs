//! Authenticated group access for training; no model work runs under group locks.

use sovra_core::training::{
    MAX_TRAINING_PEERS, TrainingGroup, TrainingPeer, TrainingPeerRequest, TrainingPeerResponse,
};

use super::{
    DeviceId, Duration, GroupId, GroupKnowledge, GroupRuntime, Groups, PeerRequest, PeerResponse,
    Refusal,
    live_projects::{GroupsNow, Membership},
};

/// Time allowed for a small question: is a run going, which models are offered.
pub(crate) const QUICK: Duration = Duration::from_secs(5);
/// Time allowed for a message that carries model values: a work packet, its
/// result, or a part of a finished model. The other computer may also have to
/// finish the round it is on and save before it answers.
pub(crate) const BULKY: Duration = Duration::from_secs(60);

/// What came back from a training question to another computer of the group.
#[derive(Debug)]
pub(crate) enum PeerReply {
    /// A checked answer.
    Answer(TrainingPeerResponse),
    /// The computer runs a Sovra that does not know this question. Ask it
    /// again much later, and show nothing alarming.
    TooOld,
    /// One of the two computers is not in the group, or the other refused.
    Refused,
    /// The answer broke the message bounds. Nothing in it is used.
    Garbled,
    /// No answer in time.
    Unreachable,
}

/// Whether this computer can train with a group.
#[derive(Debug)]
pub(crate) enum Standing {
    In(TrainingGroup),
    /// This computer has left the group, or was removed from it.
    Out,
    /// The groups are not open yet, or a saved one could not be read.
    NotKnown,
}

/// Every question names its group. Training never asks which group is on screen.
#[derive(Clone)]
pub(crate) struct GroupTraining {
    groups: GroupKnowledge,
    now: tokio::sync::watch::Receiver<GroupsNow>,
}

impl GroupRuntime {
    pub(crate) fn training(&self) -> GroupTraining {
        GroupTraining {
            groups: self.knowledge.clone(),
            now: self.now(),
        }
    }
}

impl GroupTraining {
    pub(crate) fn attach(&self, inbox: crate::training::PeerInbox) {
        *self.groups.3.write().expect("training inbox lock") = Some(inbox);
    }

    /// Whether somebody joined or left, or a group was added or left, since this was last
    /// asked.
    pub(crate) fn changed(&mut self) -> bool {
        let changed = self.now.has_changed().unwrap_or(false);
        if changed {
            self.now.mark_unchanged();
        }
        changed
    }

    pub(crate) async fn standing(&self, group: GroupId) -> Standing {
        if let Some(snapshot) = self.snapshot_of(group).await {
            return Standing::In(snapshot);
        }
        // Somebody removed this computer: the group is still here, without it.
        if let Some(groups) = self.groups.group(&group) {
            let inner = groups.inner.lock().await;
            if inner
                .roster
                .as_ref()
                .is_some_and(|roster| roster.group == group && !roster.admits(&groups.me()))
            {
                return Standing::Out;
            }
        }
        let open = matches!(*self.now.borrow(), GroupsNow::Open(_));
        match self.groups.membership(&group).await {
            Membership::Out if open => Standing::Out,
            Membership::Out | Membership::In | Membership::Unknown => Standing::NotKnown,
        }
    }

    /// What this computer is in `group`.
    pub(crate) fn device_in(&self, group: GroupId) -> Option<DeviceId> {
        self.groups.group(&group).map(|groups| groups.me())
    }

    async fn build_snapshot(groups: &std::sync::Arc<Groups>) -> Option<TrainingGroup> {
        let inner = groups.inner.lock().await;
        let roster = inner.roster.as_ref()?;
        let me = groups.me();
        if !roster.admits(&me) {
            return None;
        }
        let now = super::now().millis();
        let peers = roster
            .people
            .values()
            .flat_map(|person| {
                person
                    .devices
                    .iter()
                    .filter(|(id, _)| **id != me)
                    .map(|(id, device)| TrainingPeer {
                        device: *id,
                        name: format!("{} · {}", person.name, device.name),
                        online: inner.last_seen.get(id).is_some_and(|seen| {
                            now.saturating_sub(seen.millis()) < sovra_core::group::ONLINE_WINDOW_MS
                        }),
                        // The training actor fills these in for its own run.
                        helping: false,
                        rounds: 0,
                    })
            })
            .take(MAX_TRAINING_PEERS)
            .collect();
        Some(TrainingGroup {
            id: roster.group,
            name: roster.name.clone(),
            this_device: me,
            peers,
        })
    }

    pub(crate) async fn snapshot_of(&self, group: GroupId) -> Option<TrainingGroup> {
        let groups = self.groups.group(&group)?;
        Self::build_snapshot(&groups).await
    }

    /// Whether this computer can be in a group that `snapshots` does not list: the groups
    /// are not all open yet, or a saved one could not be read.
    pub(crate) async fn may_miss_one(&self) -> bool {
        if !matches!(*self.now.borrow(), GroupsNow::Open(_)) {
            return true;
        }
        let Some(host) = self.groups.host() else {
            return true;
        };
        let state = host.state.lock().await;
        state.groups.iter().any(|groups| groups.is_unreadable())
    }

    pub(crate) async fn snapshots(&self) -> Vec<TrainingGroup> {
        let mut out = Vec::new();
        for (_, groups) in self.groups.all_groups() {
            if let Some(snapshot) = Self::build_snapshot(&groups).await {
                out.push(snapshot);
            }
        }
        out
    }

    /// "Person · Computer" for this computer, as the list of `group` has it. A person can
    /// have another name in each group.
    pub(crate) async fn identity_in(&self, group: GroupId) -> Option<String> {
        let groups = self.groups.group(&group)?;
        let inner = groups.inner.lock().await;
        let roster = inner.roster.as_ref()?;
        let me = groups.me();
        roster.people.values().find_map(|person| {
            person
                .devices
                .get(&me)
                .map(|device| format!("{} · {}", person.name, device.name))
        })
    }

    pub(crate) async fn permits(&self, group: GroupId, peer: DeviceId) -> bool {
        let Some(groups) = self.groups.group(&group) else {
            return false;
        };
        let inner = groups.inner.lock().await;
        inner.roster.as_ref().is_some_and(|roster| {
            roster.group == group && roster.admits(&groups.me()) && roster.admits(&peer)
        })
    }

    /// Every opted-in group snapshot and the combined toggle count across all groups.
    pub(crate) async fn help_permitted_groups(&self) -> (Vec<TrainingGroup>, u64) {
        let mut opted_in = Vec::new();
        let mut turned_on = 0u64;
        for (_, groups) in self.groups.all_groups() {
            let help_train = {
                let inner = groups.inner.lock().await;
                turned_on = turned_on.wrapping_add(inner.help_turned_on);
                inner.record.help_train
            };
            if help_train && let Some(snapshot) = Self::build_snapshot(&groups).await {
                opted_in.push(snapshot);
            }
        }
        (opted_in, turned_on)
    }

    /// Whether `group` specifically has "Help the group train" turned on.
    pub(crate) async fn group_help_permitted(&self, group: GroupId) -> bool {
        let Some(groups) = self.groups.group(&group) else {
            return false;
        };
        groups.inner.lock().await.record.help_train
    }

    /// Asks one computer of the group a training question. Both computers must
    /// be in `group` before the question leaves and still when the answer is
    /// back, and the answer's bounded parts are checked before it is returned.
    /// No group lock is held while the question is out.
    pub(crate) async fn ask(
        &self,
        group: GroupId,
        peer: DeviceId,
        work: TrainingPeerRequest,
        limit: Duration,
    ) -> PeerReply {
        let Some(groups) = self.groups.group(&group) else {
            return PeerReply::Unreachable;
        };
        let address = {
            let inner = groups.inner.lock().await;
            let allowed = inner.roster.as_ref().is_some_and(|roster| {
                roster.group == group && roster.admits(&groups.me()) && roster.admits(&peer)
            });
            if !allowed {
                return PeerReply::Refused;
            }
            Groups::address_of(&inner.record, peer)
        };
        let Ok(response) = groups
            .ask_within(&address, PeerRequest::Training { group, work }, limit)
            .await
        else {
            return PeerReply::Unreachable;
        };
        if !self.permits(group, peer).await {
            return PeerReply::Refused;
        }
        match response {
            PeerResponse::Training { work } if work.validate().is_ok() => PeerReply::Answer(work),
            PeerResponse::Training { .. } => PeerReply::Garbled,
            // A computer on the first training release with its switch off.
            PeerResponse::Refused {
                reason: Refusal::NotTraining,
            } => PeerReply::Answer(TrainingPeerResponse::Unavailable),
            // It could not read the question: it does not know this message.
            PeerResponse::Refused {
                reason: Refusal::Malformed,
            } => PeerReply::TooOld,
            _ => PeerReply::Refused,
        }
    }
}

impl GroupKnowledge {
    pub(super) async fn training_request(
        &self,
        group: GroupId,
        from: DeviceId,
        work: TrainingPeerRequest,
    ) -> PeerResponse {
        let inbox = self.3.read().expect("training inbox lock").clone();
        let work = match inbox {
            Some(inbox) => inbox.request(group, from, work).await,
            None => TrainingPeerResponse::Unavailable,
        };
        PeerResponse::Training { work }
    }
}
