//! Which group a chat is for, and when Sovra may say that a group has something.
//!
//! A chat uses the shared notes of one group at most, and a question goes to that
//! group at most. An ordinary chat is **Just me**. A chat in a project follows the
//! one group the project is shared with. The person can choose for each chat. When
//! it is not clear which group something is for, the answer here is none.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::group::GroupId;
use crate::projects::{Project, ProjectBook};

/// What nobody's group is called wherever a chat shows its choice.
pub const JUST_ME: &str = "Just me";

/// What the person chose for one chat.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatFor {
    /// Nothing yet: a chat in a project follows the project, any other is Just me.
    #[default]
    Unchosen,
    /// Just me, by choice. Sovra does not offer a group here again.
    JustMe,
    Group(GroupId),
}

impl ChatFor {
    pub fn is_unchosen(&self) -> bool {
        *self == Self::Unchosen
    }

    /// The one group a chat with this choice may use, in the project it is in.
    /// A choice the project does not allow is no group, and never another one.
    pub fn group(self, project: Option<&Project>) -> Option<GroupId> {
        match self {
            Self::JustMe => None,
            Self::Unchosen => project.filter(|project| project.is_active())?.only_group(),
            Self::Group(group) => may_use(project, group).then_some(group),
        }
    }

    /// The choice for a turn whose person cannot see it. What they chose for
    /// themselves still holds; a group they chose on the computer does not.
    #[must_use]
    pub fn unseen(self) -> Self {
        match self {
            Self::JustMe => Self::JustMe,
            Self::Unchosen | Self::Group(_) => Self::Unchosen,
        }
    }

    /// As it is kept beside a saved chat. `None` when nothing was chosen.
    pub fn saved(self) -> Option<String> {
        match self {
            Self::Unchosen => None,
            Self::JustMe => Some("just_me".to_owned()),
            Self::Group(group) => Some(group.to_hex()),
        }
    }

    /// Older chats have nothing saved. What cannot be read is Just me.
    pub fn from_saved(saved: Option<&str>) -> Self {
        saved.map_or(Self::Unchosen, |saved| {
            GroupId::from_hex(saved).map_or(Self::JustMe, Self::Group)
        })
    }
}

/// Whether a chat in `project` may be for `group`. What a shared project's chats
/// write can reach the groups it is shared with, so no other group belongs there.
/// A project that came from a group Sovra cannot name is for none.
pub fn may_use(project: Option<&Project>, group: GroupId) -> bool {
    match project {
        None => true,
        Some(project) if project.shared_places.is_empty() => project.joined.is_none(),
        Some(project) => (project.shared_places.iter()).any(|place| place.group == group),
    }
}

/// The group a coding folder is for: the one that every project linked to it is
/// shared with. One project that is private, or shared elsewhere, makes it none.
pub fn group_of_folder(book: &ProjectBook, folder: &str) -> Option<GroupId> {
    let mut linked = (book.active().into_iter())
        .filter(|project| project.code_projects.iter().any(|linked| linked == folder))
        .map(Project::only_group);
    let first = linked.next()??;
    linked.all(|group| group == Some(first)).then_some(first)
}

/// A group this computer is in, by the name its people gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedGroup {
    pub group: GroupId,
    pub name: String,
}

/// What the runtime says about one turn. It is shown on this computer only and
/// never goes to an AI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatGroupEvent {
    /// The turn that answers `message` may use the notes of `group`.
    Using {
        session_id: String,
        message: Option<String>,
        group: GroupId,
    },
    /// Nobody's group was used, and these have something about it, best first.
    Found {
        session_id: String,
        message: Option<String>,
        groups: Vec<GroupId>,
    },
}

impl ChatGroupEvent {
    pub fn session_id(&self) -> &str {
        match self {
            Self::Using { session_id, .. } | Self::Found { session_id, .. } => session_id,
        }
    }
}

/// "Family has something about this", under the answer it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupOffer {
    /// The person's message that the groups have something about.
    pub message: String,
    /// The groups, best first. Never empty.
    pub groups: Vec<NamedGroup>,
    /// The chat uses one of them now, and the question can be asked again.
    pub taken: bool,
}

impl GroupOffer {
    /// The sentence over the buttons.
    pub fn headline(&self) -> String {
        match self.groups.as_slice() {
            [only] if self.taken => format!("This chat now uses what {} shares.", only.name),
            [only] => format!("{} has something about this.", only.name),
            [first, second] => {
                format!(
                    "{} and {} have something about this.",
                    first.name, second.name
                )
            }
            [first, rest @ ..] => format!(
                "{} and {} more of your groups have something about this.",
                first.name,
                rest.len()
            ),
            [] => String::new(),
        }
    }
}

/// The groups of this computer, and the offers that wait, one a chat at most.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatGroups {
    mine: Vec<NamedGroup>,
    offers: BTreeMap<String, GroupOffer>,
}

/// What somebody means who writes `words` after the shortcut: Just me, or the one
/// group of `choices` with that name. `None` when no group, or more than one, has it.
pub(crate) fn meant<'a>(
    words: &str,
    choices: impl Iterator<Item = &'a NamedGroup>,
) -> Option<ChatFor> {
    let words = words.trim().to_lowercase();
    if words == JUST_ME.to_lowercase() || words == "me" {
        return Some(ChatFor::JustMe);
    }
    let mut named = choices.filter(|group| group.name.trim().to_lowercase() == words);
    let first = named.next()?;
    named
        .next()
        .is_none()
        .then_some(ChatFor::Group(first.group))
}

impl ChatGroups {
    /// Every group this computer is in. Empty until they are known.
    pub fn mine(&self) -> &[NamedGroup] {
        &self.mine
    }

    pub fn named(&self, group: GroupId) -> Option<&NamedGroup> {
        self.mine.iter().find(|mine| mine.group == group)
    }

    pub(crate) fn offer(&self, chat: &str) -> Option<&GroupOffer> {
        self.offers.get(chat)
    }

    pub(crate) fn withdraw(&mut self, chat: &str) -> Option<GroupOffer> {
        self.offers.remove(chat)
    }

    /// The chats are off the screen and out of memory: what was found for them goes too.
    pub(crate) fn withdraw_all(&mut self) {
        self.offers.clear();
    }

    /// Takes the groups this computer is in now, and says which it left.
    pub(crate) fn now_in(&mut self, mine: Vec<NamedGroup>) -> Vec<GroupId> {
        let before = std::mem::replace(&mut self.mine, mine);
        let left: Vec<GroupId> = before
            .iter()
            .map(|group| group.group)
            .filter(|group| self.named(*group).is_none())
            .collect();
        for offer in self.offers.values_mut() {
            offer.groups.retain(|group| !left.contains(&group.group));
        }
        self.offers.retain(|_, offer| !offer.groups.is_empty());
        left
    }

    /// Keeps the offer for `chat`, if this computer is still in any of `groups`.
    pub(crate) fn found(&mut self, chat: &str, message: String, groups: &[GroupId]) {
        let groups: Vec<NamedGroup> = groups
            .iter()
            .filter_map(|group| self.named(*group).cloned())
            .collect();
        if groups.is_empty() {
            self.offers.remove(chat);
        } else {
            self.offers.insert(
                chat.to_owned(),
                GroupOffer {
                    message,
                    groups,
                    taken: false,
                },
            );
        }
    }

    /// The offer became the choice: what is left of it is asking again.
    pub(crate) fn taken(&mut self, chat: &str, group: GroupId) {
        if let Some(offer) = self.offers.get_mut(chat) {
            offer.groups.retain(|offered| offered.group == group);
            offer.taken = true;
            if offer.groups.is_empty() {
                self.offers.remove(chat);
            }
        }
    }
}

#[cfg(test)]
mod tests;
