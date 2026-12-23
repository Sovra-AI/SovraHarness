//! Projects: the folders a person works in, each with its own agents.
//!
//! The Code page shows one project, or **All projects**: every agent, each under
//! its project's name. Picking a project shows just that one; the others keep
//! working out of sight, and anything they need from the person reaches them
//! through the bell (`notifications.rs`), whose **Open** switches to that project.
//! Agent numbers, the number keys and "next that needs you" count every project.
//!
//! Which project is in front, and whether every project shows, is the person's
//! last choice, saved by the runtime so it survives a restart. Opening an agent,
//! from anywhere, makes its project the one in front. A project the person opened
//! stays on the list, with or without agents, until the person removes it and it
//! has no agent on the list; its folder and archived agents stay.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::CodeSessionSummary;
use super::board::{AgentBoard, AgentState, folder_name, project_of};

/// Projects the list shows before **Show all projects**: enough for everyday work,
/// few enough that this project's agents stay in sight below them.
pub const MAX_SHOWN: usize = 6;
/// Removed projects remembered; the oldest is forgotten first.
pub const MAX_HIDDEN: usize = 512;
/// The longest folder path kept; longer ones are refused when read back.
const MAX_FOLDER_BYTES: usize = 16_384;

/// What the person chose about projects, saved by the runtime as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectChoice {
    /// The project in front, by its folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<String>,
    /// Projects removed from the list, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
    /// Projects the person opened, oldest first: one without agents stays on the
    /// list until the person removes it, rather than vanishing on its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known: Vec<String>,
    /// **All projects** shows: every project's agents, each under its project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub everything: bool,
}

impl ProjectChoice {
    /// The person picked `folder`. It is in front and back on the list. Returns
    /// whether anything changed, so an unchanged choice is not saved again.
    /// Picking a project shows just that one, so **All projects** is left.
    pub fn choose(&mut self, folder: &str) -> bool {
        let left_everything = std::mem::take(&mut self.everything);
        self.put_in_front(folder) || left_everything
    }

    /// `folder` is in front, and remembered, without changing whether every project
    /// shows.
    fn put_in_front(&mut self, folder: &str) -> bool {
        let folder = plain(folder);
        if folder.is_empty() {
            return false;
        }
        let before = self.hidden.len();
        self.hidden.retain(|hidden| plain(hidden) != folder);
        let unhidden = self.hidden.len() != before;
        let learned = self.remember(folder);
        if self.chosen.as_deref().map(plain) == Some(folder) {
            return unhidden || learned;
        }
        self.chosen = Some(folder.to_owned());
        true
    }

    fn remember(&mut self, folder: &str) -> bool {
        if self.known.iter().any(|known| plain(known) == folder) {
            return false;
        }
        self.known.push(folder.to_owned());
        if self.known.len() > MAX_HIDDEN {
            self.known.remove(0);
        }
        true
    }

    /// An agent opened: wherever the person opened it from (a bell item, a phone,
    /// the list, New agent), its project comes to the front with it. **All
    /// projects** stays as it was: the agent is on that page too.
    pub fn follow(&mut self, session: &CodeSessionSummary) -> bool {
        self.put_in_front(&project_of(session))
    }

    /// **All projects**: every project's agents show, each under its project.
    pub fn show_everything(&mut self) -> bool {
        !std::mem::replace(&mut self.everything, true)
    }

    /// Takes `folder` off the list. Nothing in the folder changes; its archived
    /// agents stay archived. The project in front cannot be removed while it is
    /// the one shown: the person chooses another first, so the page never loses
    /// what it shows. Under **All projects** none is shown alone, so any can go.
    pub fn hide(&mut self, folder: &str) -> bool {
        let folder = plain(folder);
        let chosen = self.chosen.as_deref().map(plain) == Some(folder);
        if folder.is_empty()
            || (chosen && !self.everything)
            || self.hidden.iter().any(|hidden| plain(hidden) == folder)
        {
            return false;
        }
        if chosen {
            self.chosen = None;
        }
        self.known.retain(|known| plain(known) != folder);
        self.hidden.push(folder.to_owned());
        if self.hidden.len() > MAX_HIDDEN {
            self.hidden.remove(0);
        }
        true
    }

    fn is_hidden(&self, folder: &str) -> bool {
        self.hidden
            .iter()
            .any(|hidden| plain(hidden) == plain(folder))
    }

    /// Whether a saved choice can be trusted as read back from disk.
    pub fn is_valid(&self) -> bool {
        let folder_ok = |folder: &String| {
            !folder.is_empty() && folder.len() <= MAX_FOLDER_BYTES && !folder.contains('\0')
        };
        self.chosen.as_ref().is_none_or(folder_ok)
            && self.hidden.len() <= MAX_HIDDEN
            && self.hidden.iter().all(folder_ok)
            && self.known.len() <= MAX_HIDDEN
            && self.known.iter().all(folder_ok)
    }
}

/// One project on the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectEntry {
    pub folder: String,
    /// The folder's own name, as the person named it.
    pub name: String,
    /// Agents on the list, archived ones not counted.
    pub agents: usize,
    /// Archived agents, which the list's **Archived** shows.
    pub archived: usize,
    pub needs_you: usize,
    pub stuck: usize,
    pub finished: usize,
    pub working: usize,
    /// It is the project shown: in front, and **All projects** is not showing.
    pub current: bool,
    /// Same-named projects show the part after their shared parent directory.
    pub distinct_path: Option<String>,
}

impl ProjectEntry {
    /// The small mark beside its name while something waits there:
    /// `1 needs you`, `2 couldn't finish`, `1 finished`. Only the most pressing is
    /// said; the bell has the details.
    pub fn marker(&self) -> Option<String> {
        let (count, one, many) = if self.needs_you > 0 {
            (self.needs_you, "needs you", "need you")
        } else if self.stuck > 0 {
            (self.stuck, "couldn't finish", "couldn't finish")
        } else if self.finished > 0 {
            (self.finished, "finished", "finished")
        } else {
            return None;
        };
        Some(format!("{count} {}", if count == 1 { one } else { many }))
    }

    /// Whether something there waits for the person.
    pub fn waiting(&self) -> bool {
        self.needs_you + self.stuck + self.finished > 0
    }

    /// Whether what waits there calls for the person: a question or a step that went
    /// wrong. Finished work is good news, said calmly, never with an alarm.
    pub fn calls_you(&self) -> bool {
        self.needs_you + self.stuck > 0
    }

    /// The words under its name: what waits, else how many agents it has.
    pub fn line(&self) -> String {
        if let Some(marker) = self.marker() {
            return marker;
        }
        match (self.agents, self.working) {
            (0, _) => "No sessions yet".to_owned(),
            (agents, 0) => agents_word(agents),
            (agents, working) => format!("{} · {working} working", agents_word(agents)),
        }
    }

    /// The shortest label that omits the folders shared by all namesakes.
    pub fn heading(&self) -> String {
        self.distinct_path.as_ref().unwrap_or(&self.name).clone()
    }

    /// Its button's name for a screen reader: `Show project garden, 1 needs you`,
    /// or `Project garden, showing` for the one in front. A project sharing its
    /// name with another is named with its folder.
    pub fn label(&self) -> String {
        let name = if self.distinct_path.is_some() {
            format!("{} in {}", self.name, self.folder)
        } else {
            self.name.clone()
        };
        let mut label = if self.current {
            format!("Project {name}, showing")
        } else {
            format!("Show project {name}")
        };
        if let Some(marker) = self.marker() {
            label.push_str(", ");
            label.push_str(&marker);
        }
        label
    }

    /// The person may take it off the list: no agent of it is on the list, and
    /// it is not the one shown.
    pub fn removable(&self) -> bool {
        self.agents == 0 && !self.current
    }
}

fn agents_word(count: usize) -> String {
    if count == 1 {
        "1 session".to_owned()
    } else {
        format!("{count} sessions")
    }
}

/// Every project the person has: each project an agent worked in, archived ones
/// included, and each project the person opened, unless the person removed it, and
/// the one in front. A project with an agent on the list is always there. Sorted by
/// name, so a project keeps its place while agents work and the person switches
/// between them. `current` is the project shown; `None` under **All projects**.
pub fn entries(
    sessions: &[CodeSessionSummary],
    board: &AgentBoard,
    choice: &ProjectChoice,
    current: Option<&str>,
) -> Vec<ProjectEntry> {
    let mut found: BTreeMap<String, ProjectEntry> = BTreeMap::new();
    let entry = |folder: &str, found: &mut BTreeMap<String, ProjectEntry>| {
        let folder = plain(folder).to_owned();
        found
            .entry(folder.clone())
            .or_insert_with(|| ProjectEntry {
                name: folder_name(&folder).to_owned(),
                current: current.map(plain) == Some(folder.as_str()),
                folder,
                agents: 0,
                archived: 0,
                needs_you: 0,
                stuck: 0,
                finished: 0,
                working: 0,
                distinct_path: None,
            })
            .folder
            .clone()
    };
    for session in sessions {
        let folder = project_of(session);
        let key = entry(&folder, &mut found);
        let Some(project) = found.get_mut(&key) else {
            continue;
        };
        let archived = board
            .get(&session.id)
            .map_or(session.archived, |card| card.archived);
        if archived {
            project.archived += 1;
            continue;
        }
        project.agents += 1;
        match board.get(&session.id).map(|card| card.state) {
            Some(AgentState::NeedsYou) => project.needs_you += 1,
            Some(AgentState::Stuck) => project.stuck += 1,
            Some(AgentState::Finished) => project.finished += 1,
            Some(AgentState::Working) => project.working += 1,
            Some(AgentState::Quiet) | None => {}
        }
    }
    for known in &choice.known {
        entry(known, &mut found);
    }
    if let Some(current) = current {
        entry(current, &mut found);
    }
    let mut list: Vec<ProjectEntry> = found
        .into_values()
        .filter(|project| {
            project.current || project.agents > 0 || !choice.is_hidden(&project.folder)
        })
        .collect();
    list.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.folder.cmp(&b.folder))
    });
    // Same names are adjacent, ordered by path. The first and last have
    // exactly the prefix shared by the whole group. Stop at a folder boundary
    // so the visible part starts with a complete name, including on Windows.
    for group in list.chunk_by_mut(|a, b| a.name.to_lowercase() == b.name.to_lowercase()) {
        if group.len() < 2 {
            continue;
        }
        let first = &group[0].folder;
        let last = &group[group.len() - 1].folder;
        let shared = first
            .bytes()
            .zip(last.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let start = first.as_bytes()[..shared]
            .iter()
            .rposition(|b| matches!(b, b'/' | b'\\'))
            .map_or(0, |i| i + 1);
        for project in group {
            let tail = &project.folder[start..];
            project.distinct_path = Some(if tail.is_empty() {
                project.folder.clone()
            } else {
                tail.to_owned()
            });
        }
    }
    list
}

/// Why a folder path the person typed can't be opened, in plain words; `None` when
/// it can. Only a full path is taken (`/home/sam/garden`, `~/garden`, `C:\garden`):
/// a relative one would land wherever Sovra happens to run. A path that holds a
/// second full path, or the person's home folder twice, is two paths run together,
/// such as new typing added to old text in the box.
pub fn typed_folder_problem(typed: &str, home: Option<&str>) -> Option<&'static str> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Some("Type the folder's full path, for example ~/Projects/my-app.");
    }
    if typed.chars().any(char::is_control) {
        return Some(
            "That folder path has a line break or other hidden character in it. Type it again on one line.",
        );
    }
    let windows_drive = |text: &str| {
        let mut chars = text.chars();
        matches!(
            (chars.next(), chars.next(), chars.next()),
            (Some(letter), Some(':'), Some('\\' | '/')) if letter.is_ascii_alphabetic()
        )
    };
    let full = typed.starts_with('/')
        || typed == "~"
        || typed.starts_with("~/")
        || typed.starts_with("\\\\")
        || windows_drive(typed);
    if !full {
        return Some(
            "Type the folder's full path, starting with / or ~/ (for example ~/Projects/my-app). A short name like \"my-app\" can't tell Sovra where the folder is.",
        );
    }
    let run_together = typed.get(1..).is_some_and(|rest| {
        rest.contains("//")
            || rest.contains("/~/")
            || rest
                .char_indices()
                .any(|(at, _)| windows_drive(&rest[at..]) && at > 0)
    }) || home
        .map(|home| home.trim_end_matches(['/', '\\']))
        .filter(|home| home.len() > 1)
        .is_some_and(|home| typed.matches(home).count() > 1);
    if run_together {
        return Some(
            "That looks like two folder paths run together. Clear the box and type one full path.",
        );
    }
    None
}

/// The project in front: the person's choice, else the open agent's project, else
/// the most recently used one. `None` only while there are no projects at all.
pub fn current(
    sessions: &[CodeSessionSummary],
    choice: &ProjectChoice,
    active: Option<&CodeSessionSummary>,
) -> Option<String> {
    choice
        .chosen
        .as_deref()
        .filter(|chosen| !chosen.trim().is_empty())
        .map(|chosen| plain(chosen).to_owned())
        .or_else(|| active.map(project_of))
        .or_else(|| {
            sessions
                .iter()
                .find(|session| !session.archived)
                .or_else(|| sessions.first())
                .map(project_of)
        })
        .map(|folder| plain(&folder).to_owned())
}

/// What the list shows of `entries`. A search shows every project whose name or
/// folder holds it. Otherwise all of them when they fit or the person asked for
/// all; when there are more, the one in front, every project where something
/// waits, then others by name up to [`MAX_SHOWN`], in name order. The second value
/// is how many are left out, for **Show all projects**.
pub fn shown<'a>(
    entries: &'a [ProjectEntry],
    query: &str,
    all: bool,
) -> (Vec<&'a ProjectEntry>, usize) {
    let query = query.trim().to_lowercase();
    if !query.is_empty() {
        let found = entries
            .iter()
            .filter(|project| {
                project.name.to_lowercase().contains(&query)
                    || project.folder.to_lowercase().contains(&query)
            })
            .collect();
        return (found, 0);
    }
    if all || entries.len() <= MAX_SHOWN {
        return (entries.iter().collect(), 0);
    }
    let mut keep: Vec<bool> = entries
        .iter()
        .map(|project| project.current || project.waiting())
        .collect();
    let mut room = MAX_SHOWN.saturating_sub(keep.iter().filter(|kept| **kept).count());
    for kept in &mut keep {
        if room == 0 {
            break;
        }
        if !*kept {
            *kept = true;
            room -= 1;
        }
    }
    let list: Vec<&ProjectEntry> = entries
        .iter()
        .zip(&keep)
        .filter_map(|(project, kept)| kept.then_some(project))
        .collect();
    let left = entries.len() - list.len();
    (list, left)
}

/// Whether `folder` is the project `project` (the same folder, a trailing slash
/// aside).
pub fn same(folder: &str, project: &str) -> bool {
    plain(folder) == plain(project)
}

fn plain(folder: &str) -> &str {
    let trimmed = folder.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() { folder } else { trimmed }
}

#[cfg(test)]
#[path = "projects_tests.rs"]
mod tests;
