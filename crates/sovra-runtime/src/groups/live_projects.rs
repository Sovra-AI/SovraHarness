//! What live projects ask of the groups on this computer: what a group holds, whether
//! this computer is still in it, and to take changes for exactly one place in it.

use sovra_core::group::{
    GroupId, GroupProblem, GroupState, LiveProjectState, OpHash, ProjectSyncBody, ShareRequestId,
    Space,
};
use sovra_core::projects::SharedPlace;

use super::{GroupCommand, GroupKnowledge, GroupRuntime, Groups};

/// How far the groups of this computer are. The number moves whenever somebody joins or
/// leaves, or a group is added or left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GroupsNow {
    Starting,
    Unavailable,
    Open(u64),
}

impl GroupsNow {
    pub(super) fn changed(&mut self) {
        *self = match self {
            Self::Open(times) => Self::Open(times.wrapping_add(1)),
            Self::Starting | Self::Unavailable => Self::Open(0),
        };
    }
}

/// Whether this computer is in a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Membership {
    In,
    Out,
    /// A saved group could not be read, and it may be this one.
    Unknown,
}

impl GroupKnowledge {
    /// `Out` can only be believed once the groups of this computer are open.
    pub(super) async fn membership(&self, group: &GroupId) -> Membership {
        let Some(host) = self.host() else {
            return Membership::Unknown;
        };
        let groups = host.state.lock().await.groups.clone();
        let mut unread = false;
        for known in groups {
            if known.group().await == Some(*group) {
                return Membership::In;
            }
            unread |= known.is_unreadable();
        }
        if unread {
            Membership::Unknown
        } else {
            Membership::Out
        }
    }
}

impl GroupRuntime {
    /// How far the groups are, and a way to hear when that changes.
    pub(crate) fn now(&self) -> tokio::sync::watch::Receiver<GroupsNow> {
        self.now.clone()
    }

    pub(crate) async fn membership(&self, group: &GroupId) -> Membership {
        self.knowledge.membership(group).await
    }

    /// The only group this computer is in. With two, somebody has to say which.
    pub(crate) async fn only_group(&self) -> Option<GroupId> {
        let mut only = None;
        for (id, groups) in self.knowledge.all_groups() {
            // One that was just left is still listed for a moment.
            if groups.group().await == Some(id) && only.replace(id).is_some() {
                return None;
            }
        }
        only
    }

    /// A few characters that tell this computer from the others of `group`.
    pub(crate) fn computer_in(&self, group: &GroupId) -> Option<String> {
        let groups = self.knowledge.group(group)?;
        Some(groups.me().to_hex()[..12].to_owned())
    }

    /// What is shared at exactly this place.
    pub(crate) async fn live_project(&self, place: &SharedPlace) -> Option<LiveProjectState> {
        let groups = self.knowledge.group(&place.group)?;
        let inner = groups.inner.lock().await;
        Groups::view_of(&inner, &place.space)?
            .live_projects
            .get(&place.project_uid)
            .cloned()
    }

    /// Every place, in every group here, that holds a project with this name.
    pub(crate) async fn live_places(
        &self,
        project_uid: &str,
    ) -> Vec<(SharedPlace, LiveProjectState)> {
        let mut places = Vec::new();
        for (group, groups) in self.knowledge.all_groups() {
            let inner = groups.inner.lock().await;
            places.extend(
                std::iter::once(&inner.view)
                    .chain(inner.pairs.values())
                    .filter_map(|view| {
                        let live = view.live_projects.get(project_uid)?.clone();
                        Some((SharedPlace::new(group, view.space, project_uid), live))
                    }),
            );
        }
        places
    }

    /// Which group has this document, and for whom. Nothing when none has it any more, or
    /// when two places do.
    pub(crate) async fn document_place(&self, document: &OpHash) -> Option<(GroupId, Space)> {
        let mut only = None;
        for (group, groups) in self.knowledge.all_groups() {
            let inner = groups.inner.lock().await;
            for view in std::iter::once(&inner.view).chain(inner.pairs.values()) {
                if view.artifacts.contains_key(document)
                    && only.replace((group, view.space)).is_some()
                {
                    return None;
                }
            }
        }
        only
    }

    /// Hands changes to one place. Accepted means saved here as part of the group's
    /// history and on its way; it does not mean anybody has received them.
    pub(crate) async fn publish_live_project(
        &self,
        place: &SharedPlace,
        changes: Vec<ProjectSyncBody>,
        request_id: Option<ShareRequestId>,
    ) -> Result<(), GroupProblem> {
        let Some(groups) = self.knowledge.group(&place.group) else {
            return Err(super::not_in_that_group());
        };
        groups
            .publish_live_project_ops(place.space, changes, request_id)
            .await
    }
}

/// Whether the person at this computer may add to `space` right now. The others' computers
/// refuse what they may not add, so without this it would look shared only here.
pub(super) fn may_add(
    roster: &GroupState,
    me: &sovra_core::group::DeviceId,
    space: &Space,
) -> Result<(), GroupProblem> {
    let refuse = |words: &str| Err(GroupProblem::Other(words.to_owned()));
    let Some(member) = roster.owner_of(me) else {
        return Err(super::not_in_that_group());
    };
    if !member.role.writes() {
        return refuse(
            "You can read in this group but not add to it. Ask an admin to change that.",
        );
    }
    if !space.includes_now(roster, &member.person) {
        return refuse("You are no longer one of the people this is shared with.");
    }
    match space.other(&member.person) {
        Some(other) if !roster.people.contains_key(&other) => {
            refuse("The person you shared this with is no longer in the group.")
        }
        _ => Ok(()),
    }
}

/// The request of a command that shares a project live, if it is one. The runtime
/// answers it, since a group does not know this computer's projects.
pub(crate) struct LiveShare {
    pub(crate) group: Option<GroupId>,
    pub(crate) project_id: String,
    pub(crate) space: Space,
    pub(crate) choice: sovra_core::projects::LiveChoice,
    pub(crate) reviewed: Option<u64>,
    pub(crate) request_id: Option<ShareRequestId>,
}

impl LiveShare {
    /// Takes the request out of `command`, or gives the command back. The innermost
    /// group named is the one meant.
    pub(crate) fn take(command: GroupCommand) -> Result<Self, Box<GroupCommand>> {
        match command {
            GroupCommand::ShareProjectLive {
                project_id,
                space,
                choice,
                reviewed,
                request_id,
            } => Ok(Self {
                group: None,
                project_id,
                space,
                choice,
                reviewed,
                request_id,
            }),
            GroupCommand::In { group, command } => match Self::take(*command) {
                Ok(share) => Ok(Self {
                    group: Some(share.group.unwrap_or(group)),
                    ..share
                }),
                Err(command) => Err(Box::new(GroupCommand::In { group, command })),
            },
            other => Err(Box::new(other)),
        }
    }
}
