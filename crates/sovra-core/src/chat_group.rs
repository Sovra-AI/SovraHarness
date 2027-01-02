//! Which group a chat is for, and when Sovra may say that a group has something.
//!
//! A chat uses the shared notes of one group at most, and a question goes to that
//! group at most. An ordinary chat is **Just me**. A chat in a project follows the
//! one group the project is shared with. The person can choose for each chat. When
//! it is not clear which group something is for, the answer here is none.
//!
//! What an AI writes in such a turn can hold the group's words, so it carries a
//! [`FromGroup`] mark, and a later turn reads it only when it is for that group too.
//!
//! What a turn may read and what its answer can hold are two things. Where nobody else
//! sees what is written, a turn reads as the person does ([`FromGroup::of_project`]).
//! The mark of its answer names those who have seen all that was read for it, however
//! few ([`FromGroup::and`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::group::{GroupId, Space};
use crate::projects::{Project, ProjectBook};

mod by_hand;

pub use by_hand::{ShareTo, Who, marks_in};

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
            Self::Group(group) => {
                (project.is_none_or(|project| project.may_be_for(group))).then_some(group)
            }
        }
    }

    /// The chat is set to one group and its project is for another: it was moved there,
    /// or another chat there was first. It uses neither group, and nothing of the
    /// project, until the person chooses again.
    pub fn is_kept_from(self, project: Option<&Project>) -> bool {
        let Self::Group(group) = self else {
            return false;
        };
        project.is_some_and(|project| !project.may_be_for(group))
    }

    /// Whose computer may answer a chat with this choice when this one has no AI. It
    /// takes the choice as the person made it, also when the message came from where
    /// they cannot see it: the whole chat goes to the computer that answers.
    pub fn lender(self, project: Option<&Project>) -> Lender {
        match (self, project) {
            (_, Some(_)) => Lender::Nobody,
            (Self::Group(group), None) => Lender::Group(group),
            (Self::Unchosen | Self::JustMe, None) => Lender::OnlyOne,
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

/// What an AI is told when saved work it asked for can hold another group's words.
/// Like the other reasons, it names neither the work nor the group.
pub const LEFT_OUT: &str = "Something that fits was written with the notes of a group this \
chat does not use, so it is left out. Do not guess what it says or which group it is. \
Tell the person that it is in Sovra, where they can open it, and that a chat for that \
group can usually use it: the group is chosen above the message box.";

/// The same when it can hold what only some people of the chat's own group have seen.
/// That happens only in a project others see.
pub const LEFT_OUT_FOR_FEWER: &str = "Something that fits can hold what only some people of \
this chat's group have seen. More people see this project, so it is left out. Do not guess \
what it says or who has seen it. Tell the person that it is in Sovra, where they can open \
it, and that they can copy what they need from it into a chat that is in no project.";

/// The same when no chat can be set to that group.
pub const LEFT_OUT_FOR_GOOD: &str = "Something that fits was written with the notes of a group \
that no chat here can use now: this computer left the group, or Sovra cannot tell which group \
it was. So it is left out. Do not guess what it says or which group it is. Tell the person \
that it is in Sovra, where they can open it, and that they can copy what they need from it \
into a message.";

/// The same for what others wrote in the chat's own project.
pub const LEFT_OUT_OF_PROJECT: &str = "Some of this project was written for only some of the \
people who see it now, so it is not listed. Do not guess what it says or who wrote it. Tell the \
person that they can see all of it in the project.";

/// Why a turn that reads `turn` does not read what has the mark `mark`. `mine` says
/// whether this computer is in a group now.
pub fn why_left_out(
    turn: Option<FromGroup>,
    mark: FromGroup,
    mine: impl Fn(GroupId) -> bool,
) -> &'static str {
    if !mine(mark.group) {
        LEFT_OUT_FOR_GOOD
    } else if turn.is_some_and(|turn| turn.group == mark.group) {
        LEFT_OUT_FOR_FEWER
    } else {
        LEFT_OUT
    }
}

/// Whose computer may answer for this one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Lender {
    /// Nobody's: it is in a project, or not certain whose it may be.
    #[default]
    Nobody,
    Group(GroupId),
    /// The chat is for no group: the one group that lends an AI, if only one does.
    OnlyOne,
    /// Nobody's: the message itself can hold what not everyone there has seen.
    Withheld,
}

impl Lender {
    /// Who may still answer a message whose own words have the mark `from`. It goes to
    /// whichever computer of a group is free, so only what the whole group has seen does.
    #[must_use]
    pub fn for_words_of(self, from: FromGroup) -> Self {
        match self {
            Self::Group(group) if from.is_for_all_of(group) => self,
            Self::Group(_) | Self::OnlyOne => Self::Withheld,
            Self::Nobody | Self::Withheld => self,
        }
    }
}

/// Who sees the notes of a group that a turn may read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeenBy {
    /// The person of this computer, and maybe not everyone in the group: the notes can
    /// be of a department or between two people.
    #[default]
    Me,
    /// Everyone in the group.
    Everyone,
    /// Everyone in this part of the group.
    Only(Space),
}

impl SeenBy {
    pub(crate) fn is_me(&self) -> bool {
        *self == Self::Me
    }

    /// Those who were shown something in `space`.
    pub fn only(space: Space) -> Self {
        match space {
            Space::Group => Self::Everyone,
            Space::Pair { .. } | Space::Department { .. } => Self::Only(space),
        }
    }

    /// Those who have seen both. Two parts of a group can have nobody in common but the
    /// person here.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::Everyone, one) | (one, Self::Everyone) => one,
            (one, same) if one == same => one,
            _ => Self::Me,
        }
    }

    /// Who reads what an AI writes in `project` without being sent it: everyone the
    /// project is shared live with. Shared with more than one part of a group, only
    /// what the whole group sees is seen by all of them.
    fn of(project: Option<&Project>) -> Self {
        let mut spaces = (project.iter())
            .flat_map(|project| &project.shared_places)
            .map(|place| place.space);
        match spaces.next() {
            None => Self::Me,
            Some(first) if first != Space::Group && spaces.all(|space| space == first) => {
                Self::Only(first)
            }
            Some(_) => Self::Everyone,
        }
    }
}

/// The one group a turn may use, and which of its notes. What the AI writes in that
/// turn keeps it as a mark, because it can hold the words of those notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FromGroup {
    pub group: GroupId,
    /// A mark that does not say is read by the fewest.
    #[serde(default, skip_serializing_if = "SeenBy::is_me")]
    pub seen_by: SeenBy,
}

impl FromGroup {
    /// For a chat in `project`, where what it writes can go out by itself.
    pub fn for_chat_in(project: Option<&Project>, group: GroupId) -> Self {
        Self {
            group,
            seen_by: SeenBy::of(project),
        }
    }

    /// What an answer in `project` may be made from, also when no note was read for it:
    /// what is in the project came from its group too. Where nobody else sees the
    /// project, that is all the person sees. A group Sovra cannot name gets a mark of
    /// its own, which no group's turn fits.
    pub fn of_project(project: &Project) -> Option<Self> {
        let unknown = GroupId::unknown_of(&project.id);
        // What could still become any group's holds nothing of one.
        if project.may_be_for(unknown) {
            return None;
        }
        let place = (project.shared_places.first()).map(|place| place.group);
        let group = (project.for_group.or(place))
            .filter(|group| project.may_be_for(*group))
            .unwrap_or(unknown);
        Some(Self::for_chat_in(Some(project), group))
    }

    /// For a turn whose answer nobody but the person sees: it reads all of the group's.
    #[must_use]
    pub fn read_by_the_person(self) -> Self {
        Self {
            seen_by: SeenBy::Me,
            ..self
        }
    }

    /// For what was written by something Sovra can no longer look up, by its id. The
    /// person sees it, and no AI reads it in another chat.
    pub fn unknown(id: &str) -> Self {
        Self {
            group: GroupId::unknown_of(id),
            seen_by: SeenBy::Me,
        }
    }

    /// Whether this turn may read a note that is shared with `space`.
    pub fn reads(self, space: Space) -> bool {
        match self.seen_by {
            SeenBy::Me => true,
            SeenBy::Everyone => space == Space::Group,
            SeenBy::Only(only) => space == Space::Group || space == only,
        }
    }

    /// Whether everyone in `group` may have words with this mark, and so its computers.
    pub fn is_for_all_of(self, group: GroupId) -> bool {
        self.group == group && self.seen_by == SeenBy::Everyone
    }

    /// The mark of a history that holds both. `None` when they are of two groups, which
    /// one history never holds.
    #[must_use]
    pub fn and(self, other: Self) -> Option<Self> {
        (self.group == other.group).then(|| Self {
            seen_by: self.seen_by.and(other.seen_by),
            ..self
        })
    }

    /// Whether this turn may read what was written in a turn with the mark `other`.
    fn reads_what_is(self, other: Self) -> bool {
        self.group == other.group
            && match (self.seen_by, other.seen_by) {
                (SeenBy::Me, _) | (_, SeenBy::Everyone) => true,
                (mine, theirs) => mine == theirs,
            }
    }
}

/// Whether an AI whose answers can hold `turn` may read and write in `project`. A
/// project can become a group's, or be shared with more people, while an answer is
/// still being written.
pub fn fits_project(turn: Option<FromGroup>, project: &Project) -> bool {
    let project = FromGroup::of_project(project);
    project.map(|project| project.group) == turn.map(|turn| turn.group) && may_read(project, turn)
}

/// Whether a turn for `turn` may read what an AI wrote with `mark`. What has no mark
/// holds no group's words.
pub fn may_read(turn: Option<FromGroup>, mark: Option<FromGroup>) -> bool {
    mark.is_none_or(|mark| turn.is_some_and(|turn| turn.reads_what_is(mark)))
}

impl ProjectBook {
    /// Who has seen everything others wrote in this computer's projects for `group`, one
    /// that was deleted included: what an AI wrote from it can be anywhere in the group's
    /// work here.
    pub fn others_seen_by(&self, group: GroupId) -> SeenBy {
        (self.all().iter())
            .filter(|project| {
                !project.from_others.is_empty()
                    && FromGroup::of_project(project).is_some_and(|of| of.group == group)
            })
            .flat_map(|project| &project.from_others)
            .fold(SeenBy::Everyone, |all, others| {
                all.and(SeenBy::only(others.space))
            })
    }
}

/// The group a coding folder is for: the one that every project linked to it is
/// shared with. One project that is private, or shared elsewhere, makes it none. Of
/// the group's notes it is those that everyone those projects are shared with sees.
pub fn group_of_folder(book: &ProjectBook, folder: &str) -> Option<FromGroup> {
    let mut linked = (book.active().into_iter())
        .filter(|project| project.code_projects.iter().any(|linked| linked == folder))
        .map(|project| {
            let group = project.only_group()?;
            Some(FromGroup::for_chat_in(Some(project), group))
        });
    let first = linked.next()??;
    linked.try_fold(first, |all, one| {
        let one = one.filter(|one| one.group == all.group)?;
        let seen_by = if one.seen_by == all.seen_by {
            all.seen_by
        } else {
            SeenBy::Everyone
        };
        Some(FromGroup { seen_by, ..all })
    })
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
    /// What answers `message` may hold the words of this group.
    Using {
        session_id: String,
        message: Option<String>,
        from: FromGroup,
    },
    /// Nobody's group was used, and these have something about it, best first.
    Found {
        session_id: String,
        message: Option<String>,
        groups: Vec<GroupId>,
    },
    /// The other computers of this group were not asked, because `message` can hold what
    /// only some people there have seen.
    NotAsked {
        session_id: String,
        message: Option<String>,
        group: GroupId,
    },
}

impl ChatGroupEvent {
    pub fn session_id(&self) -> &str {
        match self {
            Self::Using { session_id, .. }
            | Self::Found { session_id, .. }
            | Self::NotAsked { session_id, .. } => session_id,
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
    /// The chats whose latest question was not sent to their group's computers.
    not_asked: BTreeMap<String, GroupId>,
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
        self.not_asked.remove(chat);
        self.offers.remove(chat)
    }

    pub(crate) fn note_not_asked(&mut self, chat: &str, group: GroupId) {
        self.not_asked.insert(chat.to_owned(), group);
    }

    /// Why the computers of the group this chat uses were not asked its latest question.
    pub(crate) fn why_not_asked(&self, chat: &str) -> Option<String> {
        let name = &self.named(*self.not_asked.get(chat)?)?.name;
        Some(format!(
            "The other computers in {name} were not asked. Your message can hold what not \
             everyone there has seen."
        ))
    }

    /// The chats are off the screen and out of memory: what was found for them goes too.
    pub(crate) fn withdraw_all(&mut self) {
        self.offers.clear();
        self.not_asked.clear();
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
