//! Spaces: who a shared thing is for. The **whole group**, **two people** ("Me &
//! Sam"), or a **department** ("Legal") that admins define in the signed membership
//! log. Each space is its own lane: its own signed history, its own lane keys (only
//! that space's computers ever get them), and its own audience when computers sync.
//! A pair's or a department's history never reaches anyone else's computer.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::fold::GroupState;
use super::keys::{DeviceId, GroupId, OpHash, PersonId};
use super::knowledge::LaneId;
use crate::swarm::department::DepartmentId;

/// Who a shared thing is for.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(tag = "space", rename_all = "snake_case")]
pub enum Space {
    /// Everyone in the group.
    #[default]
    Group,
    /// Exactly two people, in a fixed order so both name the same space.
    Pair { people: [PersonId; 2] },
    /// A department of the group, named by [`department_ref`] of its slug.
    Department { id: OpHash },
}

/// The fixed id of department `slug` in `group`, so every computer names the same
/// space and lane however the department's name or members change.
pub fn department_ref(group: &GroupId, slug: &DepartmentId) -> OpHash {
    let mut hasher = Sha256::new();
    hasher.update(b"sovra-department-v1");
    hasher.update(group.as_bytes());
    hasher.update(slug.as_str().as_bytes());
    OpHash(hasher.finalize().into())
}

impl Space {
    /// The space for two people, whichever order they are named in.
    pub fn pair(a: PersonId, b: PersonId) -> Self {
        let people = if a <= b { [a, b] } else { [b, a] };
        Self::Pair { people }
    }

    /// Its lane in `group`.
    pub fn lane(&self, group: &GroupId) -> LaneId {
        match self {
            Self::Group => LaneId::whole_group(group),
            Self::Pair { people } => {
                let mut hasher = Sha256::new();
                hasher.update(b"sovra-lane-v1/pair");
                hasher.update(group.as_bytes());
                hasher.update(people[0].as_bytes());
                hasher.update(people[1].as_bytes());
                LaneId(OpHash(hasher.finalize().into()))
            }
            Self::Department { id } => {
                let mut hasher = Sha256::new();
                hasher.update(b"sovra-lane-v1/department");
                hasher.update(group.as_bytes());
                hasher.update(id.as_bytes());
                LaneId(OpHash(hasher.finalize().into()))
            }
        }
    }

    /// Whether `person` belongs, or once belonged, to it: their shares in it stay
    /// valid after they leave a department.
    pub fn includes(&self, roster: &GroupState, person: &PersonId) -> bool {
        match self {
            Self::Group => true,
            Self::Pair { people } => people.contains(person),
            Self::Department { id } => roster
                .departments
                .get(id)
                .is_some_and(|d| d.ever.contains(person)),
        }
    }

    /// Whether `person` belongs to it **now**: who gets its keys and new content.
    pub fn includes_now(&self, roster: &GroupState, person: &PersonId) -> bool {
        match self {
            Self::Group | Self::Pair { .. } => self.includes(roster, person),
            Self::Department { id } => roster
                .departments
                .get(id)
                .is_some_and(|d| d.members.contains(person)),
        }
    }

    /// Whether `person`'s role lets them read this space. Everyone reads a
    /// two-person space they are in (it was shared with them by name); the whole
    /// group and its departments are read only by roles that read, so a
    /// Contributor adds to them without seeing them.
    fn read_by(&self, roster: &GroupState, person: &PersonId) -> bool {
        match self {
            Self::Pair { .. } => true,
            Self::Group | Self::Department { .. } => roster
                .people
                .get(person)
                .is_some_and(|member| member.role.reads()),
        }
    }

    /// When `me` belongs to this space but cannot read it (a Contributor): its own
    /// person's computers, which hold the key it adds with. `None` otherwise.
    pub fn contributor_devices(
        &self,
        roster: &GroupState,
        me: &DeviceId,
    ) -> Option<BTreeSet<DeviceId>> {
        let member = roster.owner_of(me)?;
        (self.includes_now(roster, &member.person) && !self.read_by(roster, &member.person))
            .then(|| member.devices.keys().copied().collect())
    }

    /// For a pair, the person who is not `me`.
    pub fn other(&self, me: &PersonId) -> Option<PersonId> {
        match self {
            Self::Group | Self::Department { .. } => None,
            Self::Pair { people } => people.iter().copied().find(|person| person != me),
        }
    }

    /// The computers that may hold its keys and receive its history now.
    pub fn audience(&self, roster: &GroupState) -> BTreeSet<DeviceId> {
        roster
            .people
            .values()
            .filter(|member| {
                self.includes_now(roster, &member.person) && self.read_by(roster, &member.person)
            })
            .flat_map(|member| member.devices.keys().copied())
            .collect()
    }

    /// Whether `device`'s person may receive this space's history. For pairs that
    /// includes a former member's computers; a department reaches only the
    /// computers of its current members.
    pub fn reaches(&self, roster: &GroupState, device: &DeviceId) -> bool {
        match self {
            // A computer that is not in the roster (yet) is judged by the
            // caller; one that is gets the group's history only if it reads.
            Self::Group => roster
                .owner_of(device)
                .is_none_or(|member| member.role.reads()),
            Self::Pair { .. } => roster
                .owner_of(device)
                .map(|member| member.person)
                .or_else(|| roster.former_devices.get(device).map(|(person, _)| *person))
                .is_some_and(|person| self.includes(roster, &person)),
            Self::Department { .. } => roster.owner_of(device).is_some_and(|member| {
                self.includes_now(roster, &member.person) && member.role.reads()
            }),
        }
    }

    /// Whether two computers should compare and sync this lane directly. Two devices
    /// belonging to the same person always sync their own person's history even when
    /// that person has `Role::Contributor`.
    pub fn syncs_between(&self, roster: &GroupState, me: &DeviceId, them: &DeviceId) -> bool {
        if let (Some(a), Some(b)) = (roster.owner_of(me), roster.owner_of(them))
            && a.person == b.person
        {
            return match self {
                Self::Group => true,
                Self::Pair { .. } => self.includes(roster, &a.person),
                Self::Department { .. } => self.includes_now(roster, &a.person),
            };
        }
        self.reaches(roster, me) && self.reaches(roster, them)
    }
}

/// The spaces `me` belongs to: the whole group, a pair with every other person who
/// is or was in it (so history with someone who left stays readable), and every
/// department `me` is or was in.
pub fn spaces_of(roster: &GroupState, me: &PersonId) -> Vec<Space> {
    let mut others: BTreeSet<PersonId> = roster.people.keys().copied().collect();
    others.extend(roster.former_devices.values().map(|(person, _)| *person));
    others.remove(me);
    std::iter::once(Space::Group)
        .chain(others.into_iter().map(|other| Space::pair(*me, other)))
        .chain(
            roster
                .departments
                .iter()
                .filter(|(_, d)| d.ever.contains(me))
                .map(|(id, _)| Space::Department { id: *id }),
        )
        .collect()
}

/// Which space a lane belongs to, among every pair of people the group has known.
pub fn space_of_lane(roster: &GroupState, lane: &LaneId) -> Option<Space> {
    lane_map(roster).get(lane).copied()
}

/// Every space the group has had (the whole group, each pair of people current or
/// former, and each department), by lane, for routing many operations at once.
/// A copy of [`lane_map`]; prefer that when the map is only read.
pub fn lanes_of(roster: &GroupState) -> BTreeMap<LaneId, Space> {
    (*lane_map(roster)).clone()
}

/// [`lanes_of`] without a copy. Naming a pair's lane is a hash, and there is a
/// pair for every two people, so the map is worked out once per roster and kept
/// with it.
pub fn lane_map(roster: &GroupState) -> Arc<BTreeMap<LaneId, Space>> {
    let key = LaneKeyed::of(roster);
    let cached = roster.lanes.0.get_or_init(|| build_lanes(key.clone()));
    if cached.0 == key {
        Arc::clone(&cached.1)
    } else {
        // The roster's public fields were changed after the map was made.
        build_lanes(key).1
    }
}

/// What the lane map depends on: the group, everyone it has known, its departments.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LaneKeyed {
    group: GroupId,
    people: Vec<PersonId>,
    departments: Vec<OpHash>,
}

impl LaneKeyed {
    fn of(roster: &GroupState) -> Self {
        let mut people: BTreeSet<PersonId> = roster.people.keys().copied().collect();
        people.extend(roster.former_devices.values().map(|(person, _)| *person));
        Self {
            group: roster.group,
            people: people.into_iter().collect(),
            departments: roster.departments.keys().copied().collect(),
        }
    }
}

type Lanes = (LaneKeyed, Arc<BTreeMap<LaneId, Space>>);

fn build_lanes(key: LaneKeyed) -> Lanes {
    let mut lanes = BTreeMap::from([(LaneId::whole_group(&key.group), Space::Group)]);
    for (index, a) in key.people.iter().enumerate() {
        for b in &key.people[index + 1..] {
            let space = Space::pair(*a, *b);
            lanes.insert(space.lane(&key.group), space);
        }
    }
    for id in &key.departments {
        let space = Space::Department { id: *id };
        lanes.insert(space.lane(&key.group), space);
    }
    (key, Arc::new(lanes))
}

/// The lane map kept beside a roster. It is derived from the roster, so it takes
/// no part in comparing or saving one.
#[derive(Debug, Clone, Default)]
pub(super) struct LaneCache(OnceLock<Lanes>);

impl PartialEq for LaneCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for LaneCache {}
