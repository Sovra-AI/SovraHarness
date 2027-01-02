//! Live projects: which parts of one go to a group, to which group, and under which name.
//!
//! Nothing here sends anything. The share sheet shows what [`changes`] returns and the
//! runtime sends what [`changes`] returns, so the person reads exactly what goes out.
//!
//! - A change goes only to a [`SharedPlace`] the project has written down. There is no
//!   looking for "some group that has it".
//! - Meetings and archived tasks go only where the person ticked them.
//! - What waits to be shared is saved with the change itself, so it is not forgotten when
//!   sharing fails or Sovra closes.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{BoardCard, JoinedProject, Project, ProjectBook, ProjectError, SharedPlace, refuse};
use crate::Timestamp;
use crate::group::{
    ContentHash, GroupId, LiveProjectState, MAX_LIVE_BODY_BYTES, MAX_LIVE_DETAILS_CHARS,
    MAX_LIVE_TITLE_CHARS, MAX_PROJECT_UID_BYTES, ProjectSyncBody, Space,
};

/// What goes along beside the name, the instructions and the tasks. Starts with neither.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveChoice {
    /// Meetings with their notes.
    #[serde(default)]
    pub meetings: bool,
    #[serde(default)]
    pub archived: bool,
}

/// One part of a project that changes, and is shared, on its own.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveItem {
    /// The project's name and instructions.
    About,
    /// A task on the project's first board.
    Task(u64),
    Meeting(String),
}

/// What a group calls something that has another number or ID on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveName {
    pub item: LiveItem,
    pub uid: String,
}

const LIVE: &str = "live:";
const ENDED: &str = "ended:";

impl JoinedProject {
    /// A copy of a live project, and the last change of the group's it holds.
    pub fn live(live: &LiveProjectState, note: std::path::PathBuf, written: String) -> Self {
        Self {
            shared: format!("{LIVE}{}:{}", live.project_uid, live.latest_op.to_hex()),
            by: live.shared_by.clone(),
            note,
            written,
        }
    }

    /// What the group calls it, while it is a copy of a live project.
    pub fn live_uid(&self) -> Option<&str> {
        // A name may itself hold a colon; the change after the last one never does.
        Some(self.shared.strip_prefix(LIVE)?.rsplit_once(':')?.0)
    }

    fn end_live(&mut self) {
        if let Some(rest) = self.shared.strip_prefix(LIVE) {
            self.shared = format!("{ENDED}{rest}");
        }
    }
}

/// A name every Sovra takes: short enough, and in one line.
fn fitting(raw: String, kind: &str) -> String {
    if raw.len() <= MAX_PROJECT_UID_BYTES && !raw.chars().any(char::is_control) {
        raw
    } else {
        format!("{kind}-{}", &ContentHash::of(raw.as_bytes()).to_hex()[..24])
    }
}

impl SharedPlace {
    /// Exactly these people in this group, with neither meetings nor archived tasks.
    pub fn new(group: GroupId, space: Space, project_uid: impl Into<String>) -> Self {
        Self {
            group,
            space,
            project_uid: project_uid.into(),
            choice: LiveChoice::default(),
            computer: String::new(),
            names: Vec::new(),
            waiting: BTreeSet::new(),
            problem: None,
        }
    }

    /// Whether both are the same group, the same people in it and the same project there.
    pub fn same(&self, other: &Self) -> bool {
        self.group == other.group
            && self.space == other.space
            && self.project_uid == other.project_uid
    }

    /// Something could not be shared, and the person is told so.
    pub fn not_shared(&self) -> Option<&str> {
        self.problem.as_deref().filter(|_| !self.waiting.is_empty())
    }

    /// What this part of the project is called there.
    pub fn name_of(&self, item: &LiveItem) -> String {
        if let Some(name) = self.names.iter().find(|name| name.item == *item) {
            return name.uid.clone();
        }
        let project = &self.project_uid;
        match item {
            LiveItem::About => project.clone(),
            // Two computers both number their next task 4. In a project that began
            // somewhere else, the name says whose 4 it is.
            LiveItem::Task(id) if self.computer.is_empty() => {
                fitting(format!("{project}:card:{id}"), "card")
            }
            LiveItem::Task(id) => fitting(format!("{project}:card:{}-{id}", self.computer), "card"),
            LiveItem::Meeting(id) => fitting(format!("{project}:meeting:{id}"), "mtg"),
        }
    }

    /// The part of `project` that is called `uid` there.
    pub fn item_of(&self, project: &Project, uid: &str) -> Option<LiveItem> {
        if let Some(name) = self.names.iter().find(|name| name.uid == uid) {
            return Some(name.item.clone());
        }
        let tasks = (project.all_cards()).map(|(_, card)| LiveItem::Task(card.id));
        let meetings = (project.meetings.iter()).map(|m| LiveItem::Meeting(m.id.clone()));
        tasks.chain(meetings).find(|item| self.name_of(item) == uid)
    }

    /// Writes down what the group calls `item`, unless that is the usual name.
    pub fn set_name(&mut self, item: LiveItem, uid: &str) {
        if self.name_of(&item) != uid {
            self.names.retain(|name| name.item != item);
            self.names.push(LiveName {
                item,
                uid: uid.to_owned(),
            });
        }
    }

    /// Whether a change of `item` is this place's business at all. A meeting that is
    /// still here stays here unless meetings were ticked.
    fn takes(&self, project: &Project, item: &LiveItem) -> bool {
        match item {
            LiveItem::About | LiveItem::Task(_) => true,
            LiveItem::Meeting(id) => self.choice.meetings || project.meeting(id).is_none(),
        }
    }
}

/// The ID of this computer's copy of a live project. The whole group's has the ID it
/// always had; any other audience has one of its own, so that words meant for two people
/// never land in the copy everyone's changes go to.
pub fn joined_id(group: &GroupId, space: &Space, project_uid: &str) -> String {
    let whole = match space {
        Space::Group => format!("{}:{project_uid}", group.to_hex()),
        // No name holds a line break, so no name can pass for another place.
        Space::Pair { .. } | Space::Department { .. } => format!(
            "{}\n{}\n{project_uid}",
            group.to_hex(),
            space.lane(group).0.to_hex()
        ),
    };
    format!("live-{}", &ContentHash::of(whole.as_bytes()).to_hex()[..20])
}

/// The ID this computer gives a meeting that came from a group.
pub fn joined_meeting_id(uid: &str) -> String {
    if super::valid_id(uid) {
        uid.to_owned()
    } else {
        format!("m-{}", &ContentHash::of(uid.as_bytes()).to_hex()[..20])
    }
}

/// The one place among `held` that an older copy came from. Its ID was made from the
/// group and the project's name there. Two that fit, or none, is not an answer.
pub fn exact_place<'a>(
    project: &Project,
    held: impl IntoIterator<Item = &'a SharedPlace>,
) -> Option<&'a SharedPlace> {
    let uid = project.unplaced_uid()?;
    let mut fitting = held.into_iter().filter(|place| {
        place.project_uid == uid && joined_id(&place.group, &Space::Group, uid) == project.id
    });
    let one = fitting.next()?;
    fitting.next().is_none().then_some(one)
}

/// Writes down which task and meeting is which in an older copy, which told them apart
/// by title. What fits nothing gets a new name when it changes, and so never replaces
/// somebody else's task.
pub fn name_by_title(place: &mut SharedPlace, project: &Project, there: &LiveProjectState) {
    let mut taken = BTreeSet::new();
    for card in &project.board.cards {
        let title = card.title.to_lowercase();
        let usual = format!("{}:card:{}", place.project_uid, card.id);
        let fits = |uid: &str| {
            !taken.contains(uid)
                && there.cards.get(uid).is_some_and(|known| {
                    one_line(&known.title, "Card", 120).to_lowercase() == title
                })
        };
        let uid = Some(usual)
            .filter(|uid| fits(uid))
            .or_else(|| there.cards.keys().find(|uid| fits(uid)).cloned());
        if let Some(uid) = uid {
            place.set_name(LiveItem::Task(card.id), &uid);
            taken.insert(uid);
        }
    }
    for uid in there.meetings.keys() {
        let id = joined_meeting_id(uid);
        if project.meeting(&id).is_some() {
            place.set_name(LiveItem::Meeting(id), uid);
        }
    }
}

/// Text in one line, or `fallback` when nothing is left of it.
pub fn one_line(text: &str, fallback: &str, max_chars: usize) -> String {
    let words: String = (text.chars())
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let words: String = (words.split_whitespace().collect::<Vec<_>>().join(" "))
        .chars()
        .take(max_chars)
        .collect();
    if words.is_empty() {
        fallback.to_owned()
    } else {
        words
    }
}

fn first_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn first_bytes(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// What sharing at a place starts with. `before` is the place as it was when the project
/// is shared there already: then only what was ticked since goes, and what still waits.
/// Sending the rest again would put this copy over what others changed meanwhile, and so
/// would sending a meeting that is newer in the group. `there` is what the group has.
pub fn newly_shared(
    project: &Project,
    before: Option<&SharedPlace>,
    choice: LiveChoice,
    there: Option<&LiveProjectState>,
) -> BTreeSet<LiveItem> {
    let first = before.is_none();
    let had = before.map(|place| place.choice).unwrap_or_default();
    let mut items = before.map_or_else(BTreeSet::new, |place| place.waiting.clone());
    if first {
        items.insert(LiveItem::About);
    }
    items.extend(
        (project.board.cards.iter())
            .filter(|card| {
                if card.archived {
                    choice.archived && !had.archived
                } else {
                    first
                }
            })
            .map(|card| LiveItem::Task(card.id)),
    );
    if choice.meetings && !had.meetings {
        let older_here = |meeting: &super::ProjectMeeting, item: &LiveItem| {
            before.zip(there).is_some_and(|(place, there)| {
                (there.meetings.get(&place.name_of(item)))
                    .is_some_and(|known| known.recorded_at >= meeting.updated_at)
            })
        };
        items.extend(
            (project.meetings.iter())
                .map(|meeting| (meeting, LiveItem::Meeting(meeting.id.clone())))
                .filter(|(meeting, item)| !older_here(meeting, item))
                .map(|(_, item)| item),
        );
    }
    items
}

/// Exactly what goes to `place` for `items`. `there` is what the group has now, and what
/// it has in the same words already does not go again.
///
/// A task that was archived where archived tasks are not shared goes out once, as
/// archived, in the words the group already has: everyone puts it away, and nobody reads
/// anything new. One the group never had is not mentioned.
pub fn changes(
    project: &Project,
    place: &SharedPlace,
    items: &BTreeSet<LiveItem>,
    there: Option<&LiveProjectState>,
) -> Vec<ProjectSyncBody> {
    items
        .iter()
        .filter_map(|item| change(project, place, item, there))
        .collect()
}

fn change(
    project: &Project,
    place: &SharedPlace,
    item: &LiveItem,
    there: Option<&LiveProjectState>,
) -> Option<ProjectSyncBody> {
    let project_uid = place.project_uid.clone();
    let uid = place.name_of(item);
    match item {
        LiveItem::About => {
            let name = one_line(&project.name, "Shared project", MAX_LIVE_TITLE_CHARS);
            let about = first_chars(&project.about, MAX_LIVE_DETAILS_CHARS);
            let new = there.is_none_or(|there| there.name != name || there.about != about);
            new.then_some(ProjectSyncBody::CreateOrUpdateMeta {
                project_uid,
                name,
                about,
            })
        }
        LiveItem::Task(id) => {
            let known = there.and_then(|there| there.cards.get(&uid));
            let Some(card) = project.board.cards.iter().find(|card| card.id == *id) else {
                // It went to another board, which is not shared.
                return known.map(|_| ProjectSyncBody::RemoveItem {
                    project_uid,
                    item_uid: uid,
                });
            };
            if card.archived && !place.choice.archived {
                let known = known.filter(|known| !known.archived)?;
                return Some(ProjectSyncBody::UpsertBoardCard {
                    project_uid,
                    card_uid: uid,
                    title: known.title.clone(),
                    details: known.details.clone(),
                    column: known.column,
                    archived: true,
                });
            }
            let title = one_line(&card.title, "Card", MAX_LIVE_TITLE_CHARS);
            let details = first_chars(&card.details, MAX_LIVE_DETAILS_CHARS);
            let new = known.is_none_or(|known| {
                known.title != title
                    || known.details != details
                    || known.column != card.column
                    || known.archived != card.archived
            });
            new.then_some(ProjectSyncBody::UpsertBoardCard {
                project_uid,
                card_uid: uid,
                title,
                details,
                column: card.column,
                archived: card.archived,
            })
        }
        LiveItem::Meeting(id) => {
            let Some(meeting) = project.meeting(id) else {
                return there
                    .is_some_and(|there| there.meetings.contains_key(&uid))
                    .then_some(ProjectSyncBody::RemoveItem {
                        project_uid,
                        item_uid: uid,
                    });
            };
            let title = one_line(&meeting.title, "Meeting", MAX_LIVE_TITLE_CHARS);
            let notes = first_bytes(&meeting.notes, MAX_LIVE_BODY_BYTES);
            let new = there
                .and_then(|there| there.meetings.get(&uid))
                .is_none_or(|known| known.title != title || &*known.notes != notes);
            (place.choice.meetings && new).then(|| ProjectSyncBody::UpsertMeeting {
                project_uid,
                meeting_uid: uid,
                title,
                notes: Arc::from(notes),
                recorded_at: meeting.updated_at,
            })
        }
    }
}

/// Which parts differ between two versions of a project. A reminder is this computer's
/// own, so changing one is not a change to share.
pub fn touched(before: &Project, after: &Project) -> BTreeSet<LiveItem> {
    type Seen<'a> = (&'a str, &'a str, super::BoardColumn, bool);
    fn seen(card: &BoardCard) -> Seen<'_> {
        (&card.title, &card.details, card.column, card.archived)
    }
    fn tasks(project: &Project) -> BTreeMap<u64, Seen<'_>> {
        (project.board.cards.iter())
            .map(|card| (card.id, seen(card)))
            .collect()
    }
    fn meetings(project: &Project) -> BTreeMap<&str, (&str, &str)> {
        (project.meetings.iter())
            .map(|m| (m.id.as_str(), (m.title.as_str(), m.notes.as_str())))
            .collect()
    }
    fn differing<'a, K: Ord + Copy, V: PartialEq>(
        before: &'a BTreeMap<K, V>,
        after: &'a BTreeMap<K, V>,
    ) -> impl Iterator<Item = K> + 'a {
        let gone = before.keys().filter(|key| !after.contains_key(key));
        let new = (after.iter()).filter(|(key, value)| before.get(key) != Some(value));
        gone.chain(new.map(|(key, _)| key)).copied()
    }
    let mut items = BTreeSet::new();
    if before.name != after.name || before.about != after.about {
        items.insert(LiveItem::About);
    }
    items.extend(differing(&tasks(before), &tasks(after)).map(LiveItem::Task));
    items.extend(
        differing(&meetings(before), &meetings(after)).map(|id| LiveItem::Meeting(id.to_owned())),
    );
    items
}

/// What goes out, for a person to read. Made from the changes themselves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LivePreview {
    pub name: Option<String>,
    pub about: String,
    pub tasks: Vec<String>,
    pub archived: Vec<String>,
    pub meetings: Vec<String>,
    pub notes: Vec<String>,
    pub files: Vec<String>,
    pub removed: usize,
}

impl LivePreview {
    pub fn of(changes: &[ProjectSyncBody]) -> Self {
        let mut preview = Self::default();
        for change in changes {
            match change {
                ProjectSyncBody::CreateOrUpdateMeta { name, about, .. } => {
                    preview.name = Some(name.clone());
                    preview.about.clone_from(about);
                }
                ProjectSyncBody::UpsertBoardCard {
                    title, archived, ..
                } => if *archived {
                    &mut preview.archived
                } else {
                    &mut preview.tasks
                }
                .push(title.clone()),
                ProjectSyncBody::UpsertNote { title, .. } => preview.notes.push(title.clone()),
                ProjectSyncBody::UpsertMeeting { title, .. } => {
                    preview.meetings.push(title.clone());
                }
                ProjectSyncBody::AttachFile { manifest, .. } => {
                    preview.files.push(manifest.file_name.clone());
                }
                ProjectSyncBody::RemoveItem { .. } => preview.removed += 1,
            }
        }
        preview
    }

    /// Everything that goes, in one line with how many there are of each.
    pub fn in_words(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.name.is_some() {
            parts.push(if self.about.trim().is_empty() {
                "the name".to_owned()
            } else {
                "the name and instructions".to_owned()
            });
        }
        parts.extend(
            [
                (self.tasks.len(), "task", "tasks"),
                (self.archived.len(), "archived task", "archived tasks"),
                (self.meetings.len(), "meeting", "meetings"),
                (self.notes.len(), "note", "notes"),
                (self.files.len(), "file", "files"),
                (self.removed, "removal", "removals"),
            ]
            .into_iter()
            .filter(|(count, ..)| *count > 0)
            .map(|(count, one, more)| format!("{count} {}", if count == 1 { one } else { more })),
        );
        listed(&parts)
    }
}

/// What of `project` never goes along, in one sentence.
pub fn stays_here(project: &Project) -> &'static str {
    if project.extra_boards.is_empty() {
        "Not sent: notes, files, chats, code and reminders."
    } else {
        "Not sent: notes, files, chats, code, reminders and your other boards."
    }
}

/// "a, b and c".
fn listed(parts: &[String]) -> Option<String> {
    let (last, rest) = parts.split_last()?;
    Some(if rest.is_empty() {
        last.clone()
    } else {
        format!("{} and {last}", rest.join(", "))
    })
}

impl Project {
    /// What its group calls a live copy from before places were written down.
    pub fn unplaced_uid(&self) -> Option<&str> {
        self.joined
            .as_ref()
            .filter(|_| self.shared_places.is_empty())?
            .live_uid()
    }

    /// The place with the same group, people and name.
    pub fn place(&self, like: &SharedPlace) -> Option<&SharedPlace> {
        self.shared_places.iter().find(|place| place.same(like))
    }

    /// The place for these people in this group.
    pub fn place_in(&self, group: &GroupId, space: &Space) -> Option<&SharedPlace> {
        (self.shared_places.iter()).find(|place| place.group == *group && place.space == *space)
    }

    /// Where a first share with these people goes. `computer` names this one: a copy of
    /// somebody else's project has the same ID on every computer that added it, and two
    /// of them sharing it on must not write over each other.
    pub fn new_place(&self, group: GroupId, space: Space, computer: &str) -> SharedPlace {
        let uid = if self.joined.is_some() {
            format!("{}-{computer}", self.id)
        } else {
            self.id.clone()
        };
        SharedPlace::new(group, space, uid)
    }
}

impl ProjectBook {
    /// The project that is shared at this place, deleted ones included.
    pub fn at_place(&self, place: &SharedPlace) -> Option<&Project> {
        self.projects
            .iter()
            .find(|project| project.place(place).is_some())
    }

    /// The project that what is shared at `place` belongs in. A new ID when another copy
    /// has the usual one: that one's place is not this one, or nobody knows.
    pub fn id_for_copy(&self, place: &SharedPlace) -> String {
        if let Some(project) = self.at_place(place) {
            return project.id.clone();
        }
        let usual = joined_id(&place.group, &place.space, &place.project_uid);
        let mut id = usual.clone();
        let mut number = 2;
        while self.get(&id).is_some() {
            id = format!("{usual}-{number}");
            number += 1;
        }
        id
    }

    /// Writes into the change just made what of it still has to be shared, so both are
    /// saved together. `before` is the project as it was.
    pub fn mark_unshared(&mut self, before: &Project) -> Option<Project> {
        let project = (self.projects.iter_mut()).find(|project| project.id == before.id)?;
        let unplaced = project.unplaced_uid().is_some();
        if !unplaced && project.shared_places.is_empty() {
            return None;
        }
        let items = touched(before, project);
        if items.is_empty() {
            return None;
        }
        if unplaced {
            project.unplaced.extend(items);
            return Some(project.clone());
        }
        let mut places = std::mem::take(&mut project.shared_places);
        for place in &mut places {
            let wanted: Vec<_> = (items.iter())
                .filter(|item| place.takes(project, item))
                .cloned()
                .collect();
            place.waiting.extend(wanted);
        }
        project.shared_places = places;
        Some(project.clone())
    }

    /// Writes down where an older copy came from. What was changed meanwhile goes there.
    pub fn set_found_place(
        &mut self,
        id: &str,
        mut place: SharedPlace,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.change(id, now, |project| {
            if project.unplaced_uid().is_none() {
                return refuse("This project already has its group.");
            }
            project.for_group = Some(place.group);
            let items = std::mem::take(&mut project.unplaced);
            place.waiting.extend(
                items
                    .into_iter()
                    .filter(|item| place.takes(project, item))
                    .collect::<Vec<_>>(),
            );
            project.shared_places.push(place);
            Ok(())
        })
    }

    /// A place took what `sent` held, and gets what changes from now on.
    pub fn start_sharing(
        &mut self,
        sent: &Project,
        mut place: SharedPlace,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        let Some(project) = self.get(&sent.id) else {
            return refuse("This project is no longer here.");
        };
        place.problem = None;
        place.waiting = (touched(sent, project).into_iter())
            .filter(|item| place.takes(project, item))
            .collect();
        self.add_shared_place(&sent.id, place, now)
    }

    /// Forgets why sharing did not work, before it is tried again.
    pub fn try_sharing_again(&mut self, now: Timestamp) -> Vec<Project> {
        let waiting: Vec<_> = (self.projects.iter())
            .filter(|project| project.shared_places.iter().any(|p| p.problem.is_some()))
            .map(|project| project.id.clone())
            .collect();
        let clear = |project: &mut Project| {
            for place in &mut project.shared_places {
                place.problem = None;
            }
            Ok(())
        };
        (waiting.iter())
            .filter_map(|id| self.change(id, now, clear).ok())
            .collect()
    }

    /// The group took what `sent` held. What changed since then still waits.
    pub fn set_shared(
        &mut self,
        place: &SharedPlace,
        sent: &Project,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.change(&sent.id, now, |project| {
            let since = touched(sent, project);
            if let Some(known) = (project.shared_places.iter_mut()).find(|known| known.same(place))
            {
                known.waiting.retain(|item| since.contains(item));
                known.problem = None;
            }
            Ok(())
        })
    }

    /// Keeps why it could not be shared. What waits goes on waiting.
    pub fn set_not_shared(
        &mut self,
        id: &str,
        place: &SharedPlace,
        why: &str,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.change(id, now, |project| {
            if let Some(known) = (project.shared_places.iter_mut()).find(|known| known.same(place))
            {
                known.problem = Some(why.to_owned());
            }
            Ok(())
        })
    }

    /// Later changes no longer go to this place. What is there already stays there.
    pub fn forget_shared_place(
        &mut self,
        id: &str,
        place: Option<&SharedPlace>,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.change(id, now, |project| {
            project
                .shared_places
                .retain(|known| !place.is_some_and(|place| known.same(place)));
            project.end_live_copy();
            Ok(())
        })
    }
}

impl Project {
    /// A copy whose last place is gone is an ordinary project. Otherwise it would look
    /// like an older copy whose group has yet to be found.
    pub(super) fn end_live_copy(&mut self) {
        if self.shared_places.is_empty() {
            self.unplaced.clear();
            if let Some(joined) = &mut self.joined {
                joined.end_live();
            }
        }
    }
}

#[cfg(test)]
mod tests;
