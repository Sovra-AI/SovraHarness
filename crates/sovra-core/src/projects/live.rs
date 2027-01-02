//! Live projects: which parts of one go to a group, to which group, and under which name.
//!
//! Nothing here sends anything. The share sheet shows what [`changes`] returns and the
//! runtime sends what [`changes`] returns, so the person reads exactly what goes out.
//!
//! - A change goes only to a [`SharedPlace`] the project has written down. There is no
//!   looking for "some group that has it".
//! - Meetings and archived tasks go only where the person ticked them.
//! - What others in the group wrote goes only to the people they wrote it for, until the
//!   person changes that text ([`FromOthers`]). Every text counts on its own: moving
//!   somebody's task says nothing of what stands in it.
//! - What waits to be shared is saved with the change itself, so it is not forgotten when
//!   sharing fails or Sovra closes.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{JoinedProject, Project, ProjectBook, ProjectError, SharedPlace, refuse};
use crate::Timestamp;
use crate::chat_group::{FromGroup, SeenBy};
use crate::group::{
    ContentHash, GroupId, LiveProjectState, MAX_LIVE_BODY_BYTES, MAX_LIVE_DETAILS_CHARS,
    MAX_LIVE_TITLE_CHARS, MAX_PROJECT_UID_BYTES, OpHash, ProjectSyncBody, Space,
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
    /// The project's name.
    Name,
    /// Its instructions.
    About,
    /// A task on the project's first board: that it is there, and where it stands. What
    /// it says is a part of its own.
    Task(u64),
    TaskTitle(u64),
    TaskDetails(u64),
    /// A meeting: that it is there.
    Meeting(String),
    MeetingTitle(String),
    MeetingNotes(String),
}

impl LiveItem {
    fn whole_task(id: u64) -> [Self; 3] {
        [Self::Task(id), Self::TaskTitle(id), Self::TaskDetails(id)]
    }

    fn whole_meeting(id: &str) -> [Self; 3] {
        [
            Self::Meeting(id.to_owned()),
            Self::MeetingTitle(id.to_owned()),
            Self::MeetingNotes(id.to_owned()),
        ]
    }

    /// The task or meeting a part belongs to. A group has one name for all of it.
    #[must_use]
    pub fn whole(&self) -> Self {
        match self {
            Self::Name | Self::About => Self::About,
            Self::Task(id) | Self::TaskTitle(id) | Self::TaskDetails(id) => Self::Task(*id),
            Self::Meeting(id) | Self::MeetingTitle(id) | Self::MeetingNotes(id) => {
                Self::Meeting(id.clone())
            }
        }
    }
}

/// Texts in a project that somebody else wrote, and the people of the group they wrote
/// them for. They go to nobody else from here. A text the person changes is theirs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FromOthers {
    pub space: Space,
    pub items: BTreeSet<LiveItem>,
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
        let item = item.whole();
        if let Some(name) = self.names.iter().find(|name| name.item == item) {
            return name.uid.clone();
        }
        let project = &self.project_uid;
        match &item {
            LiveItem::Name | LiveItem::About => project.clone(),
            // Two computers both number their next task 4. In a project that began
            // somewhere else, the name says whose 4 it is.
            LiveItem::Task(id) | LiveItem::TaskTitle(id) | LiveItem::TaskDetails(id) => {
                let whose = if self.computer.is_empty() {
                    id.to_string()
                } else {
                    format!("{}-{id}", self.computer)
                };
                fitting(format!("{project}:card:{whose}"), "card")
            }
            LiveItem::Meeting(id) | LiveItem::MeetingTitle(id) | LiveItem::MeetingNotes(id) => {
                fitting(format!("{project}:meeting:{id}"), "mtg")
            }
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
            LiveItem::Name
            | LiveItem::About
            | LiveItem::Task(_)
            | LiveItem::TaskTitle(_)
            | LiveItem::TaskDetails(_) => true,
            LiveItem::Meeting(id) | LiveItem::MeetingTitle(id) | LiveItem::MeetingNotes(id) => {
                self.choice.meetings || project.meeting(id).is_none()
            }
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
        items.extend([LiveItem::Name, LiveItem::About]);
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
            .flat_map(|card| LiveItem::whole_task(card.id)),
    );
    if choice.meetings && !had.meetings {
        let older_here = |meeting: &super::ProjectMeeting| {
            before.zip(there).is_some_and(|(place, there)| {
                let uid = place.name_of(&LiveItem::Meeting(meeting.id.clone()));
                (there.meetings.get(&uid))
                    .is_some_and(|known| known.recorded_at >= meeting.updated_at)
            })
        };
        items.extend(
            (project.meetings.iter())
                .filter(|meeting| !older_here(meeting))
                .flat_map(|meeting| LiveItem::whole_meeting(&meeting.id)),
        );
    }
    items
}

/// Exactly what goes to `place` for `items`. `there` is what the group has now, and what
/// it has in the same words already does not go again.
///
/// Every text goes on its own. One that did not change here, or that somebody else wrote
/// for other people, goes in the words this place already has. A task or meeting it never
/// had goes only when all of its words may.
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
    (parts(project, place, items, there))
        .filter_map(Result::ok)
        .collect()
}

/// How many parts of the project the people at `place` do not get, because others wrote
/// them for other people.
pub fn held_back(
    project: &Project,
    place: &SharedPlace,
    there: Option<&LiveProjectState>,
) -> usize {
    let all = newly_shared(project, None, place.choice, None);
    let held = (parts(project, place, &all, there))
        .filter(Result::is_err)
        .count();
    let words = [
        (LiveItem::Name, &project.name),
        (LiveItem::About, &project.about),
    ]
    .into_iter()
    .filter(|(item, text)| !text.trim().is_empty() && !project.may_read(item, &place.space));
    held + words.count()
}

/// A task or meeting that stays here, because others wrote it for other people.
struct ForOthers;

type Part = Result<ProjectSyncBody, ForOthers>;

fn parts<'a>(
    project: &'a Project,
    place: &'a SharedPlace,
    items: &'a BTreeSet<LiveItem>,
    there: Option<&'a LiveProjectState>,
) -> impl Iterator<Item = Part> + 'a {
    let whole: BTreeSet<_> = items.iter().map(LiveItem::whole).collect();
    whole.into_iter().filter_map(move |whole| match &whole {
        LiveItem::Name | LiveItem::About => about_part(project, place, items, there).map(Ok),
        LiveItem::Task(id) | LiveItem::TaskTitle(id) | LiveItem::TaskDetails(id) => {
            task_part(project, place, *id, items, there)
        }
        LiveItem::Meeting(id) | LiveItem::MeetingTitle(id) | LiveItem::MeetingNotes(id) => {
            meeting_part(project, place, id, items, there)
        }
    })
}

/// The name and the instructions travel together, and are still two texts: the one that
/// did not change, or is not for these people, goes as they have it.
fn about_part(
    project: &Project,
    place: &SharedPlace,
    items: &BTreeSet<LiveItem>,
    there: Option<&LiveProjectState>,
) -> Option<ProjectSyncBody> {
    const UNNAMED: &str = "Shared project";
    let goes = |item: &LiveItem, known: bool| {
        (items.contains(item) || !known) && project.may_read(item, &place.space)
    };
    let known = there.filter(|there| !there.name.is_empty());
    let name = if goes(&LiveItem::Name, known.is_some()) {
        one_line(&project.name, UNNAMED, MAX_LIVE_TITLE_CHARS)
    } else {
        known.map_or_else(|| UNNAMED.to_owned(), |known| known.name.clone())
    };
    let about = if goes(&LiveItem::About, known.is_some()) {
        first_chars(&project.about, MAX_LIVE_DETAILS_CHARS)
    } else {
        known.map_or_else(String::new, |known| known.about.clone())
    };
    let new = known.is_none_or(|known| known.name != name || known.about != about);
    new.then(|| ProjectSyncBody::CreateOrUpdateMeta {
        project_uid: place.project_uid.clone(),
        name,
        about,
    })
}

fn task_part(
    project: &Project,
    place: &SharedPlace,
    id: u64,
    items: &BTreeSet<LiveItem>,
    there: Option<&LiveProjectState>,
) -> Option<Part> {
    let [whole, title, details] = LiveItem::whole_task(id);
    let (project_uid, uid) = (place.project_uid.clone(), place.name_of(&whole));
    let known = there.and_then(|there| there.cards.get(&uid));
    let Some(card) = project.board.cards.iter().find(|card| card.id == id) else {
        // It went to another board, which is not shared.
        return known.map(|_| {
            Ok(ProjectSyncBody::RemoveItem {
                project_uid,
                item_uid: uid,
            })
        });
    };
    let put_away = card.archived && !place.choice.archived;
    let my_title = || one_line(&card.title, "Card", MAX_LIVE_TITLE_CHARS);
    let my_details = || first_chars(&card.details, MAX_LIVE_DETAILS_CHARS);
    let Some(known) = known else {
        if put_away {
            return None;
        }
        if !project.may_read(&title, &place.space)
            || !(card.details.is_empty() || project.may_read(&details, &place.space))
        {
            return Some(Err(ForOthers));
        }
        return Some(Ok(ProjectSyncBody::UpsertBoardCard {
            project_uid,
            card_uid: uid,
            title: my_title(),
            details: my_details(),
            column: card.column,
            archived: card.archived,
        }));
    };
    let goes =
        |item: &LiveItem| !put_away && items.contains(item) && project.may_read(item, &place.space);
    let mut next = known.clone();
    if goes(&title) {
        next.title = my_title();
    }
    if goes(&details) {
        next.details = my_details();
    }
    if put_away {
        next.archived = true;
    } else if items.contains(&whole) {
        next.column = card.column;
        next.archived = card.archived;
    }
    (next != *known).then_some(Ok(ProjectSyncBody::UpsertBoardCard {
        project_uid,
        card_uid: uid,
        title: next.title,
        details: next.details,
        column: next.column,
        archived: next.archived,
    }))
}

fn meeting_part(
    project: &Project,
    place: &SharedPlace,
    id: &str,
    items: &BTreeSet<LiveItem>,
    there: Option<&LiveProjectState>,
) -> Option<Part> {
    let [whole, title, notes] = LiveItem::whole_meeting(id);
    let (project_uid, uid) = (place.project_uid.clone(), place.name_of(&whole));
    let known = there.and_then(|there| there.meetings.get(&uid));
    let Some(meeting) = project.meeting(id) else {
        return known.map(|_| {
            Ok(ProjectSyncBody::RemoveItem {
                project_uid,
                item_uid: uid,
            })
        });
    };
    if !place.choice.meetings {
        return None;
    }
    let goes = |item: &LiveItem| {
        (items.contains(item) || known.is_none()) && project.may_read(item, &place.space)
    };
    if known.is_none() && !(goes(&title) && (meeting.notes.is_empty() || goes(&notes))) {
        return Some(Err(ForOthers));
    }
    let new_title = match known {
        Some(known) if !goes(&title) => known.title.clone(),
        _ => one_line(&meeting.title, "Meeting", MAX_LIVE_TITLE_CHARS),
    };
    let new_notes = match known {
        Some(known) if !goes(&notes) => known.notes.clone(),
        _ => Arc::from(first_bytes(&meeting.notes, MAX_LIVE_BODY_BYTES)),
    };
    let new = known.is_none_or(|known| known.title != new_title || known.notes != new_notes);
    new.then_some(Ok(ProjectSyncBody::UpsertMeeting {
        project_uid,
        meeting_uid: uid,
        title: new_title,
        notes: new_notes,
        recorded_at: meeting.updated_at,
    }))
}

/// Which texts differ between two versions of a project, on any of its boards. No text
/// and an empty one are the same. Without a version before, every text is new.
fn rewritten(before: Option<&Project>, after: &Project) -> BTreeSet<LiveItem> {
    fn texts(project: &Project) -> BTreeMap<LiveItem, &str> {
        let about = [
            (LiveItem::Name, project.name.as_str()),
            (LiveItem::About, project.about.as_str()),
        ];
        let tasks = project.all_cards().flat_map(|(_, card)| {
            [
                (LiveItem::TaskTitle(card.id), card.title.as_str()),
                (LiveItem::TaskDetails(card.id), card.details.as_str()),
            ]
        });
        let meetings = project.meetings.iter().flat_map(|meeting| {
            [
                (
                    LiveItem::MeetingTitle(meeting.id.clone()),
                    meeting.title.as_str(),
                ),
                (
                    LiveItem::MeetingNotes(meeting.id.clone()),
                    meeting.notes.as_str(),
                ),
            ]
        });
        (about.into_iter().chain(tasks).chain(meetings))
            .filter(|(_, text)| !text.is_empty())
            .collect()
    }
    let (before, after) = (before.map(texts).unwrap_or_default(), texts(after));
    let gone = before.keys().filter(|item| !after.contains_key(item));
    let new = (after.iter()).filter(|(item, text)| before.get(item) != Some(text));
    gone.chain(new.map(|(item, _)| item)).cloned().collect()
}

/// Which parts there are to share after a change. A reminder is this computer's own, so
/// changing one is not a change to share. A task that comes back to the first board, or
/// out of the archive, brings its words along: they may have changed while it was away.
pub fn touched(before: &Project, after: &Project) -> BTreeSet<LiveItem> {
    type Stands = (super::BoardColumn, bool);
    fn tasks(project: &Project) -> BTreeMap<u64, Stands> {
        (project.board.cards.iter())
            .map(|card| (card.id, (card.column, card.archived)))
            .collect()
    }
    let mut items = rewritten(Some(before), after);
    let (old, new) = (tasks(before), tasks(after));
    for id in old.keys().filter(|id| !new.contains_key(id)) {
        items.insert(LiveItem::Task(*id));
    }
    for (id, stands) in new.iter().filter(|(id, now)| old.get(id) != Some(now)) {
        let was_seen = old.get(id).is_some_and(|(_, archived)| !archived);
        if was_seen || stands.1 {
            items.insert(LiveItem::Task(*id));
        } else {
            items.extend(LiveItem::whole_task(*id));
        }
    }
    let here = |project: &Project, id: &str| project.meeting(id).is_some();
    for meeting in &before.meetings {
        if !here(after, &meeting.id) {
            items.insert(LiveItem::Meeting(meeting.id.clone()));
        }
    }
    for meeting in &after.meetings {
        if !here(before, &meeting.id) {
            items.insert(LiveItem::Meeting(meeting.id.clone()));
        }
    }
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
        "Not sent: notes, files, chats, saved work, code and reminders."
    } else {
        "Not sent: notes, files, chats, saved work, code, reminders and your other boards."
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
    /// Whether this text may go to the people of `space` from here: the person wrote it,
    /// or it came from these very people.
    pub fn may_read(&self, item: &LiveItem, space: &Space) -> bool {
        (self.from_others.iter())
            .all(|others| others.space == *space || !others.items.contains(item))
    }

    /// What a text in it can hold of a group when the person sends it by hand. Somebody
    /// in the project's group can have written it, and those it was written for have
    /// seen it.
    pub fn words_from(&self, item: &LiveItem) -> Option<FromGroup> {
        let seen_by = (self.from_others.iter())
            .filter(|others| others.items.contains(item))
            .fold(SeenBy::Everyone, |all, others| {
                all.and(SeenBy::only(others.space))
            });
        FromGroup::of_project(self).map(|of| FromGroup { seen_by, ..of })
    }

    /// Whether anything in it that others wrote may not go to the people of `space`.
    pub fn holds_back_from(&self, space: &Space) -> bool {
        self.from_others.iter().any(|others| others.space != *space)
    }

    /// The project without what others wrote for the people of a space that `hidden` is
    /// true of: what is left may be used where more people see what comes of it. `None`
    /// when that is all of it.
    pub fn without_words_for(&self, hidden: impl Fn(Space) -> bool) -> Option<Self> {
        let hidden: BTreeSet<&LiveItem> = (self.from_others.iter())
            .filter(|others| hidden(others.space))
            .flat_map(|others| &others.items)
            .collect();
        if hidden.is_empty() {
            return None;
        }
        let mut left = self.clone();
        if hidden.contains(&LiveItem::Name) {
            "This project".clone_into(&mut left.name);
        }
        if hidden.contains(&LiveItem::About) {
            left.about.clear();
        }
        for board in std::iter::once(&mut left.board).chain(&mut left.extra_boards) {
            board.cards.retain_mut(|card| {
                if hidden.contains(&LiveItem::TaskDetails(card.id)) {
                    card.details.clear();
                }
                !hidden.contains(&LiveItem::TaskTitle(card.id))
            });
        }
        left.meetings.retain_mut(|meeting| {
            if hidden.contains(&LiveItem::MeetingNotes(meeting.id.clone())) {
                meeting.notes.clear();
            }
            !hidden.contains(&LiveItem::MeetingTitle(meeting.id.clone()))
        });
        (left != *self).then_some(left)
    }

    /// Writes down who wrote these texts: others, for the people of `space`, or the
    /// person at this computer.
    fn written_by(&mut self, items: &BTreeSet<LiveItem>, others: Option<Space>) {
        for known in &mut self.from_others {
            known.items.retain(|item| !items.contains(item));
        }
        self.from_others.retain(|known| !known.items.is_empty());
        let Some(space) = others.filter(|_| !items.is_empty()) else {
            return;
        };
        match (self.from_others.iter_mut()).find(|known| known.space == space) {
            Some(known) => known.items.extend(items.iter().cloned()),
            None => self.from_others.push(FromOthers {
                space,
                items: items.clone(),
            }),
        }
    }

    /// Tasks Sovra just made out of a meeting's notes say what the notes say. When others
    /// wrote those, the tasks are theirs as well.
    fn tasks_from_others(&self, before: &Self) -> Vec<(LiveItem, Space)> {
        let of = |item: LiveItem| {
            (self.from_others.iter())
                .find(|others| others.items.contains(&item))
                .map(|others| others.space)
        };
        let is_new = |id: u64| !before.all_cards().any(|(_, card)| card.id == id);
        (self.meetings.iter())
            .flat_map(|meeting| {
                let notes = of(LiveItem::MeetingNotes(meeting.id.clone()));
                let title = of(LiveItem::MeetingTitle(meeting.id.clone()));
                (meeting.actions.iter())
                    .filter(|action| is_new(action.card_id))
                    .flat_map(move |action| {
                        [
                            notes.map(|space| (LiveItem::TaskTitle(action.card_id), space)),
                            title.map(|space| (LiveItem::TaskDetails(action.card_id), space)),
                        ]
                    })
            })
            .flatten()
            .collect()
    }

    /// What its group calls a live copy from before places were written down.
    pub fn unplaced_uid(&self) -> Option<&str> {
        self.joined
            .as_ref()
            .filter(|_| self.shared_places.is_empty())?
            .live_uid()
    }

    /// The group's document a one-time copy was made from, when nobody wrote down which
    /// group that was.
    pub fn copied_from_unknown(&self) -> Option<OpHash> {
        let joined = self.joined.as_ref().filter(|_| self.groups().is_empty())?;
        OpHash::from_hex(&joined.shared).ok()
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

    /// Writes into the change just made whose words it holds now and what of it still has
    /// to be shared, so that all of it is saved together. `before` is the project as it
    /// was. `None` when there is nothing to write down.
    pub fn mark_unshared(&mut self, before: &Project) -> Option<Project> {
        let project = (self.projects.iter_mut()).find(|project| project.id == before.id)?;
        let others = project.from_others.clone();
        if !others.is_empty() {
            project.written_by(&rewritten(Some(before), project), None);
            for (item, space) in project.tasks_from_others(before) {
                project.written_by(&BTreeSet::from([item]), Some(space));
            }
        }
        let unplaced = project.unplaced_uid().is_some();
        let items = if unplaced || !project.shared_places.is_empty() {
            touched(before, project)
        } else {
            BTreeSet::new()
        };
        if items.is_empty() {
            return (project.from_others != others).then(|| project.clone());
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

    /// Writes down that what changed in the project since `before` came from others, who
    /// wrote it for the people of `space`. Without `before` all of it did.
    pub fn came_from(
        &mut self,
        id: &str,
        before: Option<&Project>,
        space: Space,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.change(id, now, |project| {
            project.written_by(&rewritten(before, project), Some(space));
            Ok(())
        })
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
            project.now_for(place.group)?;
            let items = std::mem::take(&mut project.unplaced);
            // Nobody wrote down whose words are in it. All that was not changed here since
            // counts as the group's.
            let mut theirs = rewritten(None, project);
            theirs.retain(|item| !items.contains(item));
            project.written_by(&theirs, Some(place.space));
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

    /// Writes down that a one-time copy came from `group`, where it was shared with the
    /// people of `space`. Its name is theirs; what they wrote stands in a note of its own.
    pub fn set_copied_from(
        &mut self,
        id: &str,
        group: GroupId,
        space: Space,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.change(id, now, |project| {
            let first = project.for_group.is_none();
            project.now_for(group)?;
            if first {
                project.written_by(&BTreeSet::from([LiveItem::Name]), Some(space));
            }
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
        if let Some(why) = project.not_for(place.group) {
            return refuse(why.words());
        }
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
            project.end_places(|known| place.is_some_and(|place| known.same(place)));
            Ok(())
        })
    }
}

impl Project {
    /// Whether nothing else is different in `other` than what Sovra writes down about the
    /// sharing by itself: what still waits to go out, and why it could not.
    pub fn is_same_work(&self, other: &Self) -> bool {
        if self.revision == other.revision {
            return self.id == other.id;
        }
        let words = |project: &Self| {
            let mut words = project.clone();
            words.revision = 0;
            words.updated_at = Timestamp(0);
            for place in &mut words.shared_places {
                place.waiting.clear();
                place.problem = None;
            }
            words
        };
        words(self) == words(other)
    }

    /// Forgets the places that are over. What came from them is still in the project, so
    /// whom it is for stays. A copy whose last place is gone is an ordinary project:
    /// otherwise it would look like an older copy whose group has yet to be found.
    pub(super) fn end_places(&mut self, over: impl Fn(&SharedPlace) -> bool) {
        self.in_two_groups |= self.groups().len() > 1;
        self.shared_places.retain(|place| !over(place));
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
