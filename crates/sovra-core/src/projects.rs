//! Projects: one named place for the chats, files and notes of one piece of work.
//!
//! A project is a lens over things Sovra already keeps. It holds the IDs of its
//! chats and where its files are; it never holds their contents. Everything a
//! project chat may read, and everything the other chats must not, is decided
//! here ([`ProjectBook::files_for`], [`ProjectBook::may_recall`]). The runtime
//! asks before every read, so the rules do not depend on the AI or the window.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Timestamp;

mod meetings;
mod recording;
pub use recording::*;
mod reminders;
pub use meetings::{
    MAX_MEETING_NOTES, MAX_MEETING_TITLE, MAX_MEETINGS, MeetingAction, MeetingDraft,
    ProjectMeeting, STALE_MEETING, meeting_actions,
};
pub use reminders::{parse_reminder, task_with_reminder};

mod artifacts;
mod board;
pub use board::{
    BOARD_COLOR_COUNT, BoardAction, BoardCard, BoardColumn, DEFAULT_BOARD_ID, DEFAULT_BOARD_NAME,
    MAX_BOARD_NAME, MAX_BOARDS, ProjectBoard, board_name_valid,
};

mod chat;
mod code;
pub(crate) use chat::asks_for_a_routine;
pub use chat::{
    ChatProject, NoteRequest, OperationRequest, PROJECT_HELP, ProjectAction, ProjectEdit,
    ProjectGuidance, ProjectRequest, ProjectSection, asks_to_change_board, documents_only,
    lets_change_board, note_request, operation_request, project_action,
};

pub mod live;
pub use live::{FromOthers, LiveChoice, LiveItem, LiveName, LivePreview};

mod sharing;
pub use sharing::{
    JoinedProject, OfferedProject, ProjectAudience, ProjectGroup, ProjectPublication,
    SHARED_PROJECT, SharedPiece, SharedPlace, chat_piece, has_shared_chat, my_shared,
    my_shared_in_space, offered_projects, offered_projects_for_person, shared_text,
};

/// Kind under which projects are kept in the shared record table.
pub const PROJECT_RECORD: &str = "project";
pub const MAX_PROJECTS: usize = 500;
pub const MAX_PROJECT_NAME: usize = 80;
pub const MAX_PROJECT_ABOUT: usize = 4_000;
pub const MAX_PROJECT_SOURCES: usize = 200;
pub const MAX_PROJECT_CHATS: usize = 10_000;
pub const MAX_PROJECT_NOTE: usize = 100_000;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ProjectError(pub String);

fn refuse<T>(message: impl Into<String>) -> Result<T, ProjectError> {
    Err(ProjectError(message.into()))
}

/// What a thing in a project is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// A folder on this computer, read where it is.
    Folder,
    /// A copy of one file, kept in the project's own folder.
    File,
    /// Words the person wrote, kept as a text file in the project's own folder.
    Note,
}

/// One thing a project's chats can read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSource {
    /// The full path on this computer, with links resolved.
    pub path: PathBuf,
    pub kind: SourceKind,
    /// Switched off, it stays in the project but is not read.
    pub on: bool,
    /// The folder was already connected for every chat when it was added, so
    /// other chats keep reading it.
    #[serde(default)]
    pub shared: bool,
}

impl ProjectSource {
    /// The name a person knows it by.
    pub fn label(&self) -> String {
        let name = match self.kind {
            SourceKind::Note => self.path.file_stem(),
            SourceKind::Folder | SourceKind::File => self.path.file_name(),
        };
        let name = name.map_or_else(
            || self.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        // Titles from older chat exports included an internal ID. Show the
        // words that follow without renaming the file or touching its text.
        if self.kind == SourceKind::Note
            && name.starts_with("## ")
            && let Some(words) = without_message_id(&name)
        {
            return if words.is_empty() {
                "Conversation notes".into()
            } else {
                words.to_owned()
            };
        }
        name
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    /// Moves by one with every save, so a stale copy never replaces a newer one.
    pub revision: u64,
    pub name: String,
    /// What the person wants every chat in the project to know.
    #[serde(default)]
    pub about: String,
    /// Local Code workspace identifiers, never file grants or shared contents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code_projects: Vec<String>,
    /// Explicit links to saved work. Work from the project's own chats
    /// follows those chats automatically and does not need a second entry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifact_ids: Vec<String>,
    #[serde(default)]
    pub sources: Vec<ProjectSource>,
    /// A project owns this board even before its first chat.
    #[serde(default)]
    pub board: ProjectBoard,
    /// Additional named boards inside this project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_boards: Vec<ProjectBoard>,
    /// The highest number a task had on a board that was deleted, so that no later task
    /// gets it: "Move task #3 to Done" in an old chat must not mean another one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub last_task: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub meetings: Vec<ProjectMeeting>,
    /// Chats in the project, by conversation ID. A chat is in one project at most.
    #[serde(default)]
    pub chats: Vec<String>,
    /// The project's own folder for copied files and notes, once it has one.
    #[serde(default)]
    pub home: Option<PathBuf>,
    /// Set when it was added from a group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joined: Option<JoinedProject>,
    /// Every place this project is shared live, whether it was shared from here or joined.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_places: Vec<SharedPlace>,
    /// The one group this project is for, from the moment anything in it came from that
    /// group: it was shared there, joined from there, or a chat in it used the group's
    /// notes. It stays when sharing ends, because what came from the group stays too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_group: Option<crate::group::GroupId>,
    /// It was in two groups at once, before that was refused. Words of both may be in it,
    /// so it is for neither, also once the sharing is over.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_two_groups: bool,
    /// What others wrote in it, and for whom. It is shared with nobody else from here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub from_others: Vec<FromOthers>,
    /// Changes of a live copy whose group is not known yet. They go nowhere until it is.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub unplaced: std::collections::BTreeSet<LiveItem>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[serde(default)]
    pub deleted_at: Option<Timestamp>,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde gives a reference to what it may skip"
)]
fn is_zero(number: &u64) -> bool {
    *number == 0
}

/// Said when a project that is for one group is meant for a second one.
pub const FOR_ANOTHER_GROUP: &str = "This project is for another of your groups, and a project \
     is for one group at most. Send a copy of it instead, or start a new project.";

/// Why a project may not be for a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotFor {
    /// It is for this other one.
    For(crate::group::GroupId),
    /// It came from a group, and nobody wrote down which.
    Unknown,
    /// It was in two groups at once.
    TwoGroups,
}

impl NotFor {
    /// Why, for a person who just chose a group. `name` is the group it is for, when
    /// that one is known.
    pub fn reason(self, name: Option<&str>) -> String {
        match (self, name) {
            (Self::For(_), Some(name)) => {
                format!("This project is for {name}. A project is for one group at most.")
            }
            (Self::For(_), None) => {
                "This project is for another group. A project is for one group at most.".to_owned()
            }
            (Self::Unknown, _) => {
                "Sovra can't tell which group this project came from, so it can't be shared live."
                    .to_owned()
            }
            (Self::TwoGroups, _) => {
                "This project was in two of your groups, and a project is for one group at most. \
                 Nothing is sent from it any more."
                    .to_owned()
            }
        }
    }

    /// The reason, where the group's name is not at hand.
    pub fn words(self) -> &'static str {
        match self {
            Self::For(_) => FOR_ANOTHER_GROUP,
            Self::Unknown => {
                "Sovra can't tell which group this project came from, so it can't be used \
                 with a group. Send a copy of it instead, or start a new project."
            }
            Self::TwoGroups => {
                "This project was in two of your groups, and a project is for one group at \
                 most. Nothing is sent from it any more. Send each group a copy of it instead."
            }
        }
    }
}

impl Project {
    pub fn is_active(&self) -> bool {
        self.deleted_at.is_none()
    }

    /// The group its chats are for by themselves: the one it is shared with. Without
    /// exactly one there is none, so a chat never has to guess between two.
    pub fn only_group(&self) -> Option<crate::group::GroupId> {
        let first = self.shared_places.first()?.group;
        self.cannot_take(first).is_none().then_some(first)
    }

    /// The group it is for, when it is known and there is just one.
    pub fn its_group(&self) -> Option<crate::group::GroupId> {
        let mut groups = self.groups().into_iter();
        groups
            .next()
            .filter(|_| !self.in_two_groups && groups.next().is_none())
    }

    /// Whether this project may be shared live with `group`, and its chats may use that
    /// group's notes. A project is for one group at most: what one of them wrote is read
    /// by every chat in the project, and goes out with every later change. One that was
    /// added from a group Sovra cannot name is for none.
    pub fn may_be_for(&self, group: crate::group::GroupId) -> bool {
        self.not_for(group).is_none()
    }

    /// As [`Project::may_be_for`], with the reason.
    pub fn not_for(&self, group: crate::group::GroupId) -> Option<NotFor> {
        if self.joined.is_some() && !self.in_two_groups && self.groups().is_empty() {
            return Some(NotFor::Unknown);
        }
        self.cannot_take(group)
    }

    /// Why nothing that comes from `group` may be put into this project, if so. Unlike
    /// [`Project::not_for`] it lets a copy whose group is not known take it from there:
    /// that is how its group becomes known.
    pub fn cannot_take(&self, group: crate::group::GroupId) -> Option<NotFor> {
        let groups = self.groups();
        if self.in_two_groups || groups.len() > 1 {
            return Some(NotFor::TwoGroups);
        }
        (groups.into_iter())
            .find(|known| *known != group)
            .map(NotFor::For)
    }

    /// Every group this project is known to have something from, or to be shared with.
    fn groups(&self) -> std::collections::BTreeSet<crate::group::GroupId> {
        (self.for_group.into_iter())
            .chain(self.shared_places.iter().map(|place| place.group))
            .collect()
    }

    /// From now on it is for `group`, unless it was for another one.
    fn now_for(&mut self, group: crate::group::GroupId) -> Result<(), ProjectError> {
        if let Some(why) = self.cannot_take(group) {
            return refuse(why.words());
        }
        self.for_group = Some(group);
        Ok(())
    }

    /// How many things its chats read now.
    pub fn in_use(&self) -> usize {
        self.sources.iter().filter(|source| source.on).count()
    }

    /// What is in the project, in one line, with the names its page uses. What
    /// there is none of is not mentioned. `chats`: how many of them are known.
    pub fn whats_in(&self, chats: usize) -> String {
        let tasks = (self.all_cards())
            .filter(|(_, card)| !card.archived && card.column != BoardColumn::Done)
            .count();
        let words: Vec<_> = [
            (chats, "chat", "chats"),
            (self.sources.len(), "file or note", "files and notes"),
            (tasks, "task", "tasks"),
            (self.meetings.len(), "meeting", "meetings"),
        ]
        .into_iter()
        .filter(|(count, ..)| *count > 0)
        .map(|(count, one, more)| format!("{count} {}", if count == 1 { one } else { more }))
        .collect();
        if words.is_empty() {
            "Nothing in it yet".into()
        } else {
            words.join(" · ")
        }
    }

    /// Check before writing or moving a note that needs another source.
    pub fn ensure_source_space(&self) -> Result<(), ProjectError> {
        if self.sources.len() >= MAX_PROJECT_SOURCES {
            return refuse(format!(
                "A project holds up to {MAX_PROJECT_SOURCES} things. Remove one item and try again."
            ));
        }
        Ok(())
    }

    pub fn row(&self) -> Result<crate::records::RecordRow, ProjectError> {
        let json = serde_json::to_string(self)
            .map_err(|error| ProjectError(format!("This project could not be written: {error}")))?;
        Ok(crate::records::RecordRow {
            kind: PROJECT_RECORD.into(),
            id: self.id.clone(),
            revision: self.revision,
            sort: format!("{:020}", self.created_at.millis()),
            summary_json: json.clone(),
            record_json: json,
        })
    }

    /// Reads a saved project. An unreadable one is an error, never skipped:
    /// skipping it would open its chats and files to every other chat.
    pub fn from_row(json: &str) -> Result<Self, ProjectError> {
        serde_json::from_str(json)
            .map_err(|error| ProjectError(format!("A saved project could not be read: {error}")))
    }
}

/// Project source browsing is read-only. File pages refer to a saved version,
/// never a filesystem path supplied by the renderer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SourcePage {
    #[default]
    Open,
    More(crate::file_index::CatalogCursor),
    Part {
        reference: crate::file_index::PassageRef,
        count: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceView {
    Note(String),
    Folder(Box<crate::file_index::CatalogPage>),
    Part {
        passage: Box<crate::file_index::IndexPassage>,
        count: u64,
    },
}

/// What the person asks for. Every path and ID is checked again by the book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectCommand {
    Recording(RecordingCommand),
    /// Asks for every project; answered with [`ProjectEvent::Loaded`].
    Load,
    Create {
        id: String,
        name: String,
        /// "Make this a project": the chat that starts it.
        chat: Option<String>,
    },
    Rename {
        id: String,
        name: String,
    },
    SetArtifactLink {
        id: String,
        artifact_id: String,
        linked: bool,
    },
    SetCodeLink {
        id: String,
        folder: String,
        linked: bool,
    },
    SetAbout {
        id: String,
        about: String,
    },
    SaveMeeting {
        id: String,
        meeting: MeetingDraft,
    },
    Board {
        id: String,
        board_id: Option<String>,
        revision: u64,
        action: BoardAction,
    },
    CreateBoard {
        id: String,
        board_id: String,
        name: String,
        color_index: u8,
    },
    RenameBoard {
        id: String,
        board_id: String,
        name: String,
        color_index: u8,
    },
    DeleteBoard {
        id: String,
        board_id: String,
    },
    MoveCardToBoard {
        id: String,
        from_board: String,
        revision: u64,
        card_id: u64,
        to_board: String,
        column: BoardColumn,
    },
    /// Files are copied into the project; folders stay where they are.
    AddPaths {
        id: String,
        paths: Vec<PathBuf>,
    },
    AddNote {
        id: String,
        title: String,
        text: String,
    },
    ReadSource {
        id: String,
        path: PathBuf,
        request: u64,
        page: Box<SourcePage>,
    },
    /// Re-read this attached folder or the project’s folder of local copies.
    RefreshSource {
        id: String,
        path: PathBuf,
    },
    SetSourceOn {
        id: String,
        path: PathBuf,
        on: bool,
    },
    /// Takes it out of the project. The person's own folder is never touched.
    RemoveSource {
        id: String,
        path: PathBuf,
    },
    AddChat {
        id: String,
        session_id: String,
    },
    RemoveChat {
        session_id: String,
    },
    /// Asks for the project's chats that the recent list does not hold.
    LoadChats {
        id: String,
    },
    /// Writes out what sharing would send, so the person can read it first.
    /// Notes that are switched on go; saved work when `saved`; only the chats named.
    /// What `to` may not have seen the words of goes only when `anyway` names it.
    PrepareShare {
        id: String,
        request: u64,
        board: bool,
        /// How the person is named in the chats they share.
        person: String,
        to: crate::chat_group::ShareTo,
        saved: bool,
        chats: Vec<String>,
        /// Chats and saved work that the person ticked after the page said why not to.
        anyway: std::collections::BTreeSet<String>,
    },
    /// Adds a project someone shared with the group, or (when `id` exists)
    /// brings this computer's copy up to `shared`.
    Join {
        id: String,
        name: String,
        by: String,
        /// The group it was shared in, and with whom there.
        from: (crate::group::GroupId, crate::group::Space),
        shared: String,
        text: String,
    },
    /// "Try again" beside changes that were saved here and not shared yet.
    ShareWaiting,
    /// Later changes no longer go to this place. What is there already stays there.
    /// Without a place: a copy whose group could not be found becomes an ordinary project.
    StopSharing {
        id: String,
        place: Option<Box<SharedPlace>>,
    },
    Delete {
        id: String,
    },
    Restore {
        id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectEvent {
    SourceRead {
        id: String,
        path: PathBuf,
        request: u64,
        result: Result<Box<SourceView>, String>,
    },
    Recording(RecordingStatus),
    Recordings {
        items: Vec<SavedRecording>,
        notice: Option<String>,
    },
    RecordingProblem(String),
    /// Local coding workspace keys, for the picker only.
    CodingProjects(Result<Vec<String>, String>),
    /// Every saved project, sent once they are read.
    Loaded(Vec<Project>),
    MeetingSaved {
        id: String,
        meeting_id: String,
        added: usize,
    },
    MeetingSaveFailed {
        id: String,
        meeting_id: String,
        message: String,
    },
    Changed(Box<Project>),
    /// Adding finished; some things may have been left out, with the reason.
    Added {
        id: String,
        added: usize,
        problems: Vec<String>,
    },
    /// Exactly what sharing would send.
    ShareReady {
        id: String,
        request: u64,
        text: String,
    },
    Failed {
        id: Option<String>,
        message: String,
    },
    /// What came of one note, said after its `Added` or `Failed`. Other
    /// things happening to the project at the same moment cannot be taken
    /// for it.
    NoteAnswered {
        id: String,
        kept: bool,
    },
}

/// Every project on this computer, deleted ones included: what was said in a
/// deleted project stays out of other chats until it is restored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectBook {
    projects: Vec<Project>,
}

fn clean_name(name: &str) -> Result<String, ProjectError> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return refuse("Give the project a name.");
    }
    if name.chars().count() > MAX_PROJECT_NAME {
        return refuse(format!(
            "Use a name of at most {MAX_PROJECT_NAME} characters."
        ));
    }
    Ok(name)
}

/// Whether this can name a project, and so a folder of its own.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

impl ProjectBook {
    pub fn new(projects: Vec<Project>) -> Self {
        Self { projects }
    }

    pub fn all(&self) -> &[Project] {
        &self.projects
    }

    /// Projects to show, most recently used first.
    pub fn active(&self) -> Vec<&Project> {
        self.listed(Project::is_active)
    }

    pub fn deleted(&self) -> Vec<&Project> {
        self.listed(|project| !project.is_active())
    }

    fn listed(&self, keep: impl Fn(&Project) -> bool) -> Vec<&Project> {
        let mut projects: Vec<_> = self.projects.iter().filter(|p| keep(p)).collect();
        projects.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        projects
    }

    pub fn get(&self, id: &str) -> Option<&Project> {
        self.projects.iter().find(|project| project.id == id)
    }

    /// Only a stored, enabled source can select a root. Never use a caller's
    /// path as a folder grant, even if it lies inside an attached folder.
    pub fn refresh_root(&self, id: &str, path: &Path) -> Result<&Path, ProjectError> {
        let Some(project) = self.get(id).filter(|project| project.is_active()) else {
            return refuse("This project is no longer here.");
        };
        let Some(source) = project.sources.iter().find(|source| source.path == path) else {
            return refuse("This item is no longer in the project.");
        };
        if !source.on {
            return refuse("Switch this item on before refreshing it.");
        }
        source
            .index_path(project)
            .filter(|root| source.kind == SourceKind::Folder || source.path.parent() == Some(*root))
            .ok_or_else(|| {
                ProjectError("This copy is missing. Add it to the project again.".into())
            })
    }

    /// The project a conversation is in, whether or not it is deleted.
    pub fn of_chat(&self, session_id: &str) -> Option<&Project> {
        self.projects
            .iter()
            .find(|project| project.chats.iter().any(|chat| chat == session_id))
    }

    /// Replaces or adds one project as saved.
    pub fn put(&mut self, project: Project) {
        match self.projects.iter_mut().find(|old| old.id == project.id) {
            Some(old) => *old = project,
            None => self.projects.push(project),
        }
    }

    fn change(
        &mut self,
        id: &str,
        now: Timestamp,
        change: impl FnOnce(&mut Project) -> Result<(), ProjectError>,
    ) -> Result<Project, ProjectError> {
        let Some(project) = self
            .projects
            .iter_mut()
            .find(|project| project.id == id && project.is_active())
        else {
            return refuse("This project is no longer here.");
        };
        let mut next = project.clone();
        change(&mut next)?;
        if next != *project {
            next.revision += 1;
            next.updated_at = now.max(project.updated_at);
            *project = next;
        }
        Ok(project.clone())
    }

    pub fn create(
        &mut self,
        id: &str,
        name: &str,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        if !valid_id(id) || self.get(id).is_some() {
            return refuse("The project could not be created. Try again.");
        }
        if self.projects.len() >= MAX_PROJECTS {
            return refuse(format!("Sovra keeps up to {MAX_PROJECTS} projects."));
        }
        let project = Project {
            id: id.to_owned(),
            revision: 1,
            name: clean_name(name)?,
            about: String::new(),
            code_projects: Vec::new(),
            artifact_ids: Vec::new(),
            sources: Vec::new(),
            meetings: Vec::new(),
            board: ProjectBoard::default(),
            extra_boards: Vec::new(),
            last_task: 0,
            chats: Vec::new(),
            home: None,
            joined: None,
            shared_places: Vec::new(),
            for_group: None,
            in_two_groups: false,
            from_others: Vec::new(),
            unplaced: std::collections::BTreeSet::new(),
            created_at: now,
            updated_at: now,
            deleted_at: None,
        };
        self.projects.push(project.clone());
        Ok(project)
    }

    pub fn rename(
        &mut self,
        id: &str,
        name: &str,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        let name = clean_name(name)?;
        self.change(id, now, |project| {
            project.name = name;
            Ok(())
        })
    }

    pub fn set_about(
        &mut self,
        id: &str,
        about: &str,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        let about = about.trim();
        if about.chars().count() > MAX_PROJECT_ABOUT {
            return refuse(format!(
                "Use at most {MAX_PROJECT_ABOUT} characters, or add a note for longer text."
            ));
        }
        self.change(id, now, |project| {
            about.clone_into(&mut project.about);
            Ok(())
        })
    }

    /// Adds things already checked by the runtime (real folders, finished
    /// copies). Adding something twice keeps the first.
    pub fn add_sources(
        &mut self,
        id: &str,
        home: Option<&Path>,
        sources: Vec<ProjectSource>,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.change(id, now, |project| {
            if project.home.is_none() {
                project.home = home.map(Path::to_path_buf);
            }
            for source in sources {
                if let Some(old) = project
                    .sources
                    .iter_mut()
                    .find(|old| old.path == source.path)
                {
                    // Added again after it was disconnected from every chat: it
                    // is this project's now, not everyone's.
                    old.shared = old.shared && source.shared;
                    continue;
                }
                project.ensure_source_space()?;
                project.sources.push(source);
            }
            Ok(())
        })
    }

    pub fn set_source_on(
        &mut self,
        id: &str,
        path: &Path,
        on: bool,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.change(id, now, |project| {
            let Some(source) = project.sources.iter_mut().find(|s| s.path == path) else {
                return refuse("That is no longer in this project.");
            };
            source.on = on;
            Ok(())
        })
    }

    pub fn remove_source(
        &mut self,
        id: &str,
        path: &Path,
        now: Timestamp,
    ) -> Result<(Project, ProjectSource), ProjectError> {
        let mut removed = None;
        let project = self.change(id, now, |project| {
            let Some(at) = project.sources.iter().position(|s| s.path == path) else {
                return refuse("That is no longer in this project.");
            };
            removed = Some(project.sources.remove(at));
            Ok(())
        })?;
        let removed =
            removed.ok_or_else(|| ProjectError("That is no longer in this project.".into()))?;
        Ok((project, removed))
    }

    /// Records which version of the group's project this one holds.
    pub fn set_joined(
        &mut self,
        id: &str,
        home: &Path,
        joined: JoinedProject,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.change(id, now, |project| {
            project.home.get_or_insert_with(|| home.to_path_buf());
            if !project.sources.iter().any(|s| s.path == joined.note) {
                project.ensure_source_space()?;
                project.sources.push(ProjectSource {
                    path: joined.note.clone(),
                    kind: SourceKind::Note,
                    on: true,
                    shared: false,
                });
            }
            project.joined = Some(joined);
            Ok(())
        })
    }

    /// Writes down that something in the project came from `group`, before it is read or
    /// sent. From then on the project is for no other group. `None` when that was known.
    pub fn set_for_group(
        &mut self,
        id: &str,
        group: crate::group::GroupId,
        now: Timestamp,
    ) -> Result<Option<Project>, ProjectError> {
        if let Some(project) = self.get(id) {
            if let Some(why) = project.not_for(group) {
                return refuse(why.words());
            }
            if project.for_group == Some(group) {
                return Ok(None);
            }
        }
        self.change(id, now, |project| {
            project.for_group = Some(group);
            Ok(())
        })
        .map(Some)
    }

    /// Remembers a place the project is shared live. The same place is kept once, as
    /// it is given now. A place in a second group is refused.
    pub fn add_shared_place(
        &mut self,
        id: &str,
        place: SharedPlace,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.change(id, now, |project| {
            project.now_for(place.group)?;
            match (project.shared_places.iter_mut()).find(|known| known.same(&place)) {
                Some(known) => *known = place,
                None => project.shared_places.push(place),
            }
            Ok(())
        })
    }

    /// Forgets every place in `group`, once the group or the sharing is over. The
    /// project stays one of that group's: what came from there is still in it.
    pub fn forget_shared_group(
        &mut self,
        id: &str,
        group: crate::group::GroupId,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.change(id, now, |project| {
            project.end_places(|place| place.group == group);
            Ok(())
        })
    }

    /// Counts everything that was done to a project since revision `before` as
    /// one change. The store only takes the next revision, so several steps that
    /// are told once must be one. Zero means the project is new.
    pub fn as_one_change(&mut self, id: &str, before: u64) -> Result<Project, ProjectError> {
        let Some(project) = self.projects.iter_mut().find(|project| project.id == id) else {
            return refuse("This project is no longer here.");
        };
        project.revision = project.revision.min(before + 1);
        Ok(project.clone())
    }

    /// Moves a chat into a project, out of any other. Returns every project
    /// that changed.
    pub fn add_chat(
        &mut self,
        id: &str,
        session_id: &str,
        now: Timestamp,
    ) -> Result<Vec<Project>, ProjectError> {
        if session_id.is_empty() || session_id.len() > 256 {
            return refuse("This chat cannot be added.");
        }
        let Some(project) = self.get(id).filter(|project| project.is_active()) else {
            return refuse("This project is no longer here.");
        };
        if project.chats.iter().any(|chat| chat == session_id) {
            return Ok(Vec::new());
        }
        if project.chats.len() >= MAX_PROJECT_CHATS {
            return refuse("This project has too many chats. Start another project.");
        }
        let mut changed = self.remove_chat(session_id, now);
        changed.push(self.change(id, now, |project| {
            project.chats.push(session_id.to_owned());
            Ok(())
        })?);
        Ok(changed)
    }

    /// Makes a chat an ordinary one again.
    pub fn remove_chat(&mut self, session_id: &str, now: Timestamp) -> Vec<Project> {
        let mut changed = Vec::new();
        for project in &mut self.projects {
            let before = project.chats.len();
            project.chats.retain(|chat| chat != session_id);
            if project.chats.len() != before {
                project.revision += 1;
                project.updated_at = now.max(project.updated_at);
                changed.push(project.clone());
            }
        }
        changed
    }

    pub fn delete(&mut self, id: &str, now: Timestamp) -> Result<Project, ProjectError> {
        self.change(id, now, |project| {
            project.deleted_at = Some(now);
            Ok(())
        })
    }

    pub fn restore(&mut self, id: &str, now: Timestamp) -> Result<Project, ProjectError> {
        let Some(project) = self
            .projects
            .iter_mut()
            .find(|project| project.id == id && !project.is_active())
        else {
            return refuse("This project is no longer here.");
        };
        project.deleted_at = None;
        project.revision += 1;
        project.updated_at = now.max(project.updated_at);
        Ok(project.clone())
    }

    /// The person connected these folders for every chat, so a project that
    /// uses one no longer keeps it to itself.
    pub fn share_folders(&mut self, paths: &[PathBuf], now: Timestamp) -> Vec<Project> {
        let mut changed = Vec::new();
        for project in &mut self.projects {
            let mut touched = false;
            for source in &mut project.sources {
                if source.kind == SourceKind::Folder
                    && !source.shared
                    && paths.contains(&source.path)
                {
                    source.shared = true;
                    touched = true;
                }
            }
            if touched {
                project.revision += 1;
                project.updated_at = now.max(project.updated_at);
                changed.push(project.clone());
            }
        }
        changed
    }

    /// Whether any project, deleted ones included, still uses this folder.
    pub fn uses_folder(&self, path: &Path) -> bool {
        self.projects.iter().any(|project| {
            project.home.as_deref() == Some(path)
                || project.sources.iter().any(|source| source.path == path)
        })
    }

    /// Folders only their own project's chats may read.
    fn private_folders(&self) -> Vec<PathBuf> {
        let mut folders = Vec::new();
        for project in &self.projects {
            folders.extend(project.home.clone());
            folders.extend(
                project
                    .sources
                    .iter()
                    .filter(|source| source.kind == SourceKind::Folder && !source.shared)
                    .map(|source| source.path.clone()),
            );
        }
        folders
    }

    /// Which files a conversation may read. `None` is work outside any chat
    /// (Code, a question from a group), which counts as an ordinary chat.
    pub fn files_for(&self, session_id: Option<&str>) -> FileScope {
        match session_id.and_then(|session| self.of_chat(session)) {
            None => FileScope::Ordinary {
                private: self.private_folders(),
            },
            Some(project) => project.file_scope(),
        }
    }

    /// Whether something learned in `source` may be used in `reader`. What is
    /// said in a project stays there; what is said outside is known everywhere.
    pub fn may_recall(&self, reader: Option<&str>, source: &str) -> bool {
        self.of_chat(source).is_none_or(|project| {
            reader
                .and_then(|session| self.of_chat(session))
                .is_some_and(|reading| reading.id == project.id)
        })
    }

    /// Whether two conversations learn into the same place. A detail may only
    /// correct or replace another that has the same readers.
    pub fn same_readers(&self, one: &str, other: &str) -> bool {
        let id = |session| self.of_chat(session).map(|project| project.id.as_str());
        id(one) == id(other)
    }

    /// What the AI is told about the project a conversation is in.
    pub fn guidance(&self, session_id: &str) -> Option<String> {
        self.of_chat(session_id).map(Project::guidance)
    }
}

impl Project {
    /// What a helper is told about it at the start of every message of its chats.
    pub fn guidance(&self) -> String {
        let mut guidance = format!(
            "This chat is in the person's project \"{}\". The connected-folder tools read only this project's own files, folders and notes.",
            self.name
        );
        if self.sources.is_empty() {
            guidance.push_str(
                " No file sources have been attached. They can press Add in the project. Check meetings, the board and saved work separately.",
            );
        }
        if !self.sources.is_empty() && self.in_use() == 0 {
            guidance.push_str(
                " All file sources are switched off. They can turn one on in the project.",
            );
        }
        if !self.about.is_empty() {
            guidance.push_str("\nWhat the person wrote about this project:\n");
            guidance.push_str(&self.about);
        }
        guidance
    }

    /// One policy for the reader and chat, even in a project without chats.
    pub fn file_scope(&self) -> FileScope {
        FileScope::Project {
            name: self.name.clone(),
            home: self.home.clone(),
            sources: self
                .sources
                .iter()
                .map(|source| (source.path.clone(), source.on))
                .collect(),
        }
    }
}

/// The files one conversation may read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileScope {
    /// Every connected folder except those kept to a project.
    Ordinary { private: Vec<PathBuf> },
    /// Only the project's things that are switched on.
    Project {
        name: String,
        home: Option<PathBuf>,
        sources: Vec<(PathBuf, bool)>,
    },
}

/// Where a path the index keeps with `/` is, inside its connected folder.
/// Built piece by piece: a `/` is not a separator in every system's long-form
/// paths, and one joined piece would hide a folder inside.
pub fn inside(root: &Path, relative: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    path.extend(relative.split('/').filter(|part| !part.is_empty()));
    path
}

impl FileScope {
    /// Whether anything in this connected folder may be read.
    pub fn allows_root(&self, root: &Path) -> bool {
        match self {
            Self::Ordinary { private } => !private.iter().any(|folder| folder == root),
            Self::Project { home, sources, .. } => {
                sources.iter().any(|(path, on)| *on && path == root)
                    || (home.as_deref() == Some(root)
                        && sources
                            .iter()
                            .any(|(path, on)| *on && path.starts_with(root)))
            }
        }
    }

    /// Whether this file, named relative to its connected folder, may be read.
    pub fn allows(&self, root: &Path, relative: &str) -> bool {
        if !self.allows_root(root) {
            return false;
        }
        let file = inside(root, relative);
        match self {
            // A folder connected for every chat can contain one kept to a project.
            Self::Ordinary { private } => !private.iter().any(|folder| file.starts_with(folder)),
            // The closest folder or file decides, so one thing inside a folder
            // can be off while the rest is on, or the other way round.
            Self::Project { sources, .. } => sources
                .iter()
                .filter(|(path, _)| file.starts_with(path))
                .max_by_key(|(path, _)| path.components().count())
                .is_some_and(|(_, on)| *on),
        }
    }
}

/// What the window keeps about projects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectsState {
    pub recording: Option<RecordingStatus>,
    pub recordings: Vec<SavedRecording>,
    pub recordings_loaded: bool,
    pub recording_notice: Option<String>,
    pub book: ProjectBook,
    pub loaded: bool,
    /// The project on the Projects page; `None` shows the list.
    pub open: Option<String>,
    /// A project being given files, until the runtime answers.
    pub adding: Option<String>,
    /// What sharing would send, once it is written out: project and text.
    pub share: Option<(String, String)>,
    /// Correlate delayed previews with their exact choice of project and audience.
    pub share_request: u64,
    pub preparing_share: bool,
    /// A retry can distinguish a new failure from an older notice still on screen.
    pub failed_updates: u64,
    /// The last thing that went wrong, in the person's words.
    pub notice: Option<String>,
    pub coding_choices: Option<Result<Vec<String>, String>>,
    /// How many notes have been answered, and the last answer: the project
    /// and whether the note was kept.
    pub note_answers: u64,
    pub note_answer: Option<(String, bool)>,
}

impl ProjectsState {
    pub fn apply(&mut self, event: &ProjectEvent) {
        match event {
            // The project reader owns the one active request and its lifetime.
            ProjectEvent::SourceRead { .. } => {}
            ProjectEvent::Recording(status) => self.recording = Some(status.clone()),
            ProjectEvent::Recordings { items, notice } => {
                self.recordings_loaded = true;
                self.recording_notice.clone_from(notice);
                self.recordings.clone_from(items);
                if self.loaded {
                    self.retain_recordings();
                }
            }
            ProjectEvent::RecordingProblem(message) => {
                // The library owns this error and clears it on refresh.
                self.recording_notice = Some(message.clone());
                self.recordings_loaded = true;
            }
            ProjectEvent::CodingProjects(choices) => self.coding_choices = Some(choices.clone()),
            ProjectEvent::Loaded(projects) => {
                self.book = ProjectBook::new(projects.clone());
                self.loaded = true;
                self.retain_recordings();
                self.forget_missing();
            }
            ProjectEvent::Changed(project) => {
                // What was written out for sharing no longer matches it.
                if self.open.as_deref() == Some(&project.id) {
                    self.share_request = self.share_request.wrapping_add(1);
                    self.preparing_share = false;
                }
                if self.share.as_ref().is_some_and(|(id, _)| *id == project.id) {
                    self.share = None;
                }
                // A late answer must not bring back an older copy.
                if self
                    .book
                    .get(&project.id)
                    .is_none_or(|known| known.revision <= project.revision)
                {
                    self.book.put((**project).clone());
                    if !project.is_active() {
                        self.retain_recordings();
                    }
                }
                // Another project changing says nothing about the open one,
                // which may be new and not answered for yet.
                if self.open.as_deref() == Some(project.id.as_str()) {
                    self.forget_missing();
                }
            }
            ProjectEvent::Added { id, problems, .. } => {
                if self.adding.as_deref() == Some(id) {
                    self.adding = None;
                }
                self.notice = (!problems.is_empty()).then(|| problems.join(" "));
            }
            ProjectEvent::ShareReady { id, request, text } => {
                if self.share_request == *request && self.open.as_ref() == Some(id) {
                    self.preparing_share = false;
                    self.share = Some((id.clone(), text.clone()));
                }
            }
            ProjectEvent::MeetingSaved { id, added, .. } => {
                if self.open.as_ref() == Some(id) {
                    self.notice = Some(match added {
                        0 => "Meeting saved.".into(),
                        1 => "Meeting saved. One task added to To do.".into(),
                        n => format!("Meeting saved. {n} tasks added to To do."),
                    });
                }
            }
            ProjectEvent::MeetingSaveFailed { id, message, .. } => {
                if self.open.as_ref() == Some(id) {
                    self.notice = Some(message.clone());
                }
            }
            ProjectEvent::Failed { id, message } => {
                self.preparing_share = false;
                self.failed_updates = self.failed_updates.saturating_add(1);
                if id.is_none() || self.adding == *id {
                    self.adding = None;
                }
                self.notice = Some(message.clone());
            }
            ProjectEvent::NoteAnswered { id, kept } => {
                self.note_answers += 1;
                self.note_answer = Some((id.clone(), *kept));
            }
        }
    }

    fn retain_recordings(&mut self) {
        self.recordings.retain(|item| {
            self.book
                .get(&item.project_id)
                .is_some_and(Project::is_active)
        });
    }

    fn forget_missing(&mut self) {
        if let Some(open) = &self.open
            && !self.book.get(open).is_some_and(Project::is_active)
        {
            self.open = None;
        }
    }

    pub fn opened(&self) -> Option<&Project> {
        self.book
            .get(self.open.as_deref()?)
            .filter(|project| project.is_active())
    }

    /// A chat whose project is deleted is put away with it.
    pub fn hides_chat(&self, session_id: &str) -> bool {
        self.book
            .of_chat(session_id)
            .is_some_and(|project| !project.is_active())
    }
}

/// Extract words from the first meaningful line. Exported conversations use
/// headings like `## 1. msg-user-3` which describe the format, not the subject.
pub fn note_title(text: &str) -> String {
    const LIMIT: usize = 48;
    let Some(line) = text.lines().find_map(|line| {
        let line = line.trim().trim_start_matches('#').trim();
        let line = without_message_id(line).unwrap_or(line);
        (!line.is_empty()).then_some(line)
    }) else {
        return "Note".into();
    };
    let start: String = line.chars().take(LIMIT).collect();
    if line.len() > start.len()
        && !line[start.len()..].starts_with(char::is_whitespace)
        && let Some((words, _)) = start.rsplit_once(' ')
    {
        return words.trim().to_owned();
    }
    start.trim().to_owned()
}

fn without_message_id(line: &str) -> Option<&str> {
    let line = line.strip_prefix("## ").unwrap_or(line);
    let line = match line.split_once(". ") {
        Some((number, rest)) if number.parse::<u64>().is_ok() => rest,
        _ => line,
    };
    let (id, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let suffix = id
        .strip_prefix("msg-user-")
        .or_else(|| id.strip_prefix("msg-assistant-"))?;
    suffix.parse::<u64>().ok().map(|_| rest.trim())
}

/// A file name that is safe on every system, from a note's title.
pub fn note_file_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let mut name = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    // Systems limit a name in bytes, and some keep a few names for devices.
    let mut bytes = 0;
    name = name
        .trim_matches('.')
        .trim()
        .chars()
        .take(80)
        .take_while(|c| {
            bytes += c.len_utf8();
            bytes <= 200
        })
        .collect();
    let name_upper = name.to_ascii_uppercase();
    let device = matches!(name_upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (name_upper.len() == 4
            && (name_upper.starts_with("COM") || name_upper.starts_with("LPT"))
            && name_upper.ends_with(|c: char| c.is_ascii_digit()));
    if name.trim().is_empty() {
        name = "Note".into();
    } else if device {
        name = format!("Note {name}");
    }
    format!("{name}.md")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_says_only_what_is_in_it() {
        let mut book = ProjectBook::default();
        let project = book.create("one", "Test", Timestamp(1)).unwrap();
        assert_eq!(project.whats_in(0), "Nothing in it yet");
        let add = |column| BoardAction::Add {
            title: "Call Malik".into(),
            details: String::new(),
            column,
        };
        book.change_board("one", 0, add(BoardColumn::ToDo), Timestamp(2))
            .unwrap();
        let project = book
            .change_board("one", 1, add(BoardColumn::Done), Timestamp(3))
            .unwrap();
        assert_eq!(
            project.whats_in(2),
            "2 chats · 1 task",
            "what is done is not waiting any more"
        );
    }

    /// Long-form Windows paths do not treat `/` as a separator, so a file two
    /// folders down has to be placed piece by piece to be found inside a
    /// folder kept to a project.
    #[cfg(windows)]
    #[test]
    fn a_long_form_windows_path_still_keeps_a_private_folder_private() {
        let root = Path::new(r"\\?\C:\Users\ann\Documents");
        let private = root.join("Garden");
        assert_eq!(
            inside(root, "Garden/plans/beds.txt"),
            Path::new(r"\\?\C:\Users\ann\Documents\Garden\plans\beds.txt")
        );
        let ordinary = FileScope::Ordinary {
            private: vec![private.clone()],
        };
        assert!(!ordinary.allows(root, "Garden/plans/beds.txt"));
        assert!(ordinary.allows(root, "Recipes/soup.txt"));

        let project = FileScope::Project {
            name: "Garden".into(),
            home: None,
            sources: vec![(root.to_path_buf(), true), (private.join("plans"), false)],
        };
        assert!(project.allows(root, "Garden/tools.txt"));
        assert!(!project.allows(root, "Garden/plans/beds.txt"));
    }

    const NOW: Timestamp = Timestamp(10);

    fn folder(path: &str, shared: bool) -> ProjectSource {
        ProjectSource {
            path: path.into(),
            kind: SourceKind::Folder,
            on: true,
            shared,
        }
    }

    fn file(path: &str) -> ProjectSource {
        ProjectSource {
            path: path.into(),
            kind: SourceKind::File,
            on: true,
            shared: false,
        }
    }

    /// Kitchen with one chat and one private folder; Garden with one chat.
    fn book() -> ProjectBook {
        let mut book = ProjectBook::default();
        book.create("kitchen", "Kitchen", NOW).unwrap();
        book.create("garden", "Garden", NOW).unwrap();
        book.add_chat("kitchen", "k1", NOW).unwrap();
        book.add_chat("garden", "g1", NOW).unwrap();
        book.add_sources(
            "kitchen",
            Some(Path::new("/data/kitchen")),
            vec![
                folder("/home/a/Documents/Kitchen", false),
                file("/data/kitchen/quote.pdf"),
            ],
            NOW,
        )
        .unwrap();
        book
    }

    #[test]
    fn a_project_is_for_a_group_only_while_it_is_shared_with_exactly_one() {
        use crate::group::{GroupId, PersonId, Space};
        let (family, work) = (GroupId([1; 32]), GroupId([2; 32]));
        let place = |group, space| SharedPlace::new(group, space, "garden");
        let mut book = book();
        assert_eq!(book.get("garden").unwrap().only_group(), None);

        let everyone = place(family, Space::Group);
        let once = book
            .add_shared_place("garden", everyone.clone(), NOW)
            .unwrap();
        assert_eq!(once.only_group(), Some(family));
        let again = book.add_shared_place("garden", everyone, NOW).unwrap();
        assert_eq!(again, once, "the same place is kept once");

        // Two sets of people in one group are still one group.
        let pair = Space::pair(PersonId([3; 32]), PersonId([4; 32]));
        let two_spaces = book
            .add_shared_place("garden", place(family, pair), NOW)
            .unwrap();
        assert_eq!(two_spaces.only_group(), Some(family));

        let refused = book.add_shared_place("garden", place(work, Space::Group), NOW);
        assert_eq!(refused.unwrap_err().to_string(), FOR_ANOTHER_GROUP);
        assert_eq!(
            book.get("garden").unwrap(),
            &two_spaces,
            "and nothing changed"
        );

        let saved = serde_json::to_string(&two_spaces).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&saved).unwrap(), two_spaces);

        // What came from Family is still in it when the sharing is over.
        let left = book.forget_shared_group("garden", family, NOW).unwrap();
        assert_eq!(left.only_group(), None);
        assert!(left.may_be_for(family) && !left.may_be_for(work));
        assert!(
            book.add_shared_place("garden", place(work, Space::Group), NOW)
                .is_err()
        );
    }

    #[test]
    fn a_project_that_used_a_groups_notes_is_for_no_other_group() {
        use crate::group::{GroupId, Space};
        let (family, work) = (GroupId([1; 32]), GroupId([2; 32]));
        let mut book = book();
        assert!(book.get("garden").unwrap().may_be_for(family));
        assert!(book.get("garden").unwrap().may_be_for(work));

        let used = book.set_for_group("garden", family, NOW).unwrap().unwrap();
        assert_eq!(used.only_group(), None, "other chats in it stay Just me");
        assert!(used.may_be_for(family) && !used.may_be_for(work));
        assert_eq!(book.set_for_group("garden", family, NOW).unwrap(), None);
        assert!(book.set_for_group("garden", work, NOW).is_err());
        let to_work = SharedPlace::new(work, Space::Group, "garden");
        assert!(book.add_shared_place("garden", to_work, NOW).is_err());
        let home = SharedPlace::new(family, Space::Group, "garden");
        let shared = book.add_shared_place("garden", home, NOW).unwrap();
        assert_eq!(shared.only_group(), Some(family));

        // Saved by a version that let a project be in two groups: for neither.
        let mut both = shared;
        both.shared_places
            .push(SharedPlace::new(work, Space::Group, "garden"));
        assert_eq!(both.only_group(), None);
        assert!(!both.may_be_for(family) && !both.may_be_for(work));
    }

    #[test]
    fn a_project_from_a_group_nobody_can_name_is_for_none() {
        let family = crate::group::GroupId([1; 32]);
        let mut copy = book().get("garden").unwrap().clone();
        copy.joined = Some(JoinedProject {
            shared: "an old copy".into(),
            by: "Mum".into(),
            note: "/p/note.md".into(),
            written: String::new(),
        });
        assert!(!copy.may_be_for(family));
        copy.for_group = Some(family);
        assert!(copy.may_be_for(family));
    }

    #[test]
    fn a_new_group_note_needs_the_same_space_as_any_other_source() {
        let mut book = book();
        let files = (0..MAX_PROJECT_SOURCES)
            .map(|i| file(&format!("/data/garden/item-{i}.txt")))
            .collect();
        let full = book.add_sources("garden", None, files, NOW).unwrap();
        assert!(full.ensure_source_space().is_err());
        let note = JoinedProject {
            shared: "ab".repeat(32),
            by: "Ann".into(),
            note: "/data/garden/shared.txt".into(),
            written: "sample".into(),
        };
        assert!(
            book.set_joined("garden", Path::new("/data/garden"), note, NOW)
                .is_err()
        );
        assert_eq!(book.get("garden"), Some(&full));
    }

    #[test]
    fn refreshing_only_accepts_a_live_enabled_source_and_uses_the_stored_root() {
        let mut book = book();
        let folder = Path::new("/home/a/Documents/Kitchen");
        let copy = Path::new("/data/kitchen/quote.pdf");
        assert_eq!(book.refresh_root("kitchen", folder).unwrap(), folder);
        assert_eq!(
            book.refresh_root("kitchen", copy).unwrap(),
            Path::new("/data/kitchen")
        );
        assert!(book.refresh_root("garden", folder).is_err());
        assert!(book.refresh_root("kitchen", &folder.join("other")).is_err());
        assert!(
            book.refresh_root("kitchen", Path::new("/data/kitchen"))
                .is_err()
        );
        book.set_source_on("kitchen", copy, false, NOW).unwrap();
        assert!(book.refresh_root("kitchen", copy).is_err());
        book.delete("kitchen", NOW).unwrap();
        assert!(book.refresh_root("kitchen", folder).is_err());
    }

    #[test]
    fn a_name_is_all_a_project_needs() {
        let mut book = ProjectBook::default();
        let made = book.create("p", "  Our   kitchen ", NOW).unwrap();
        assert_eq!(made.name, "Our kitchen");
        assert!(book.create("q", "   ", NOW).is_err());
        assert!(
            book.create("p", "Again", NOW).is_err(),
            "an ID is used once"
        );
        assert!(book.create("../x", "Bad id", NOW).is_err());
        assert!(book.create("q", &"a".repeat(81), NOW).is_err());
    }

    #[test]
    fn a_chat_is_in_one_project_at_most() {
        let mut book = book();
        let changed = book.add_chat("garden", "k1", NOW).unwrap();
        assert_eq!(changed.len(), 2, "both projects are saved");
        assert_eq!(book.of_chat("k1").unwrap().id, "garden");
        assert_eq!(book.get("kitchen").unwrap().chats.len(), 0);
        assert_eq!(book.add_chat("garden", "k1", NOW).unwrap().len(), 0);
        assert_eq!(book.remove_chat("k1", NOW).len(), 1);
        assert!(book.of_chat("k1").is_none());
    }

    #[test]
    fn a_project_chat_reads_only_its_own_files() {
        let book = book();
        let scope = book.files_for(Some("k1"));
        let kitchen = Path::new("/home/a/Documents/Kitchen");
        assert!(scope.allows(kitchen, "plan.txt"));
        assert!(scope.allows(Path::new("/data/kitchen"), "quote.pdf"));
        assert!(
            !scope.allows(Path::new("/data/kitchen"), "other.pdf"),
            "a file that is not in the project's list is not read"
        );
        assert!(!scope.allows_root(Path::new("/home/a/Documents")));
        assert!(!book.files_for(Some("g1")).allows_root(kitchen));
    }

    #[test]
    fn other_chats_do_not_read_a_projects_files() {
        let book = book();
        for session in [None, Some("ordinary")] {
            let scope = book.files_for(session);
            assert!(!scope.allows_root(Path::new("/home/a/Documents/Kitchen")));
            assert!(!scope.allows_root(Path::new("/data/kitchen")));
            // Documents itself is connected for everything and contains Kitchen.
            let documents = Path::new("/home/a/Documents");
            assert!(scope.allows(documents, "letter.txt"));
            assert!(!scope.allows(documents, "Kitchen/plan.txt"));
            assert!(scope.allows(documents, "Kitchen2/plan.txt"));
        }
    }

    #[test]
    fn a_folder_already_connected_stays_readable_everywhere() {
        let mut book = book();
        book.add_sources("garden", None, vec![folder("/home/a/Plants", true)], NOW)
            .unwrap();
        let plants = Path::new("/home/a/Plants");
        assert!(book.files_for(None).allows(plants, "rose.txt"));
        assert!(book.files_for(Some("g1")).allows(plants, "rose.txt"));
        assert!(!book.files_for(Some("k1")).allows_root(plants));
        // Connecting a private folder for everything opens it.
        let kitchen = PathBuf::from("/home/a/Documents/Kitchen");
        assert_eq!(
            book.share_folders(std::slice::from_ref(&kitchen), NOW)
                .len(),
            1
        );
        assert!(book.files_for(None).allows(&kitchen, "plan.txt"));
    }

    #[test]
    fn switching_one_thing_off_leaves_the_rest() {
        let mut book = book();
        let kitchen = Path::new("/home/a/Documents/Kitchen");
        book.add_sources(
            "kitchen",
            None,
            vec![folder("/home/a/Documents/Kitchen/Old", false)],
            NOW,
        )
        .unwrap();
        let old = Path::new("/home/a/Documents/Kitchen/Old");
        book.set_source_on("kitchen", old, false, NOW).unwrap();
        let scope = book.files_for(Some("k1"));
        assert!(!scope.allows(kitchen, "Old/plan.txt"));
        assert!(scope.allows(kitchen, "plan.txt"));
        book.set_source_on("kitchen", old, true, NOW).unwrap();
        book.set_source_on("kitchen", kitchen, false, NOW).unwrap();
        let scope = book.files_for(Some("k1"));
        assert!(scope.allows(old, "plan.txt"));
        assert!(!scope.allows_root(kitchen));
        assert_eq!(book.get("kitchen").unwrap().in_use(), 2);
    }

    #[test]
    fn what_is_said_in_a_project_stays_there() {
        let mut book = book();
        assert!(book.may_recall(Some("k1"), "k1"));
        assert!(book.may_recall(Some("k1"), "ordinary"));
        assert!(!book.may_recall(Some("ordinary"), "k1"));
        assert!(!book.may_recall(Some("g1"), "k1"));
        assert!(!book.may_recall(None, "k1"));
        assert!(!book.same_readers("k1", "ordinary"));
        assert!(book.same_readers("ordinary", "another"));
        // Deleting a project does not let its details out.
        book.delete("kitchen", NOW).unwrap();
        assert!(!book.may_recall(Some("ordinary"), "k1"));
        assert!(!book.files_for(None).allows_root(Path::new("/data/kitchen")));
    }

    #[test]
    fn a_deleted_project_comes_back_whole() {
        let mut book = book();
        let before = book.get("kitchen").unwrap().clone();
        book.delete("kitchen", NOW).unwrap();
        assert_eq!(book.active().len(), 1);
        assert_eq!(book.deleted().len(), 1);
        assert!(book.rename("kitchen", "New", NOW).is_err());
        let back = book.restore("kitchen", NOW).unwrap();
        assert_eq!(back.chats, before.chats);
        assert_eq!(back.sources, before.sources);
        assert_eq!(back.revision, before.revision + 2);
    }

    #[test]
    fn guidance_carries_what_the_person_wrote() {
        let mut book = book();
        assert!(book.guidance("ordinary").is_none());
        book.set_about("kitchen", "Budget is 8,000.", NOW).unwrap();
        let guidance = book.guidance("k1").unwrap();
        assert!(guidance.contains("Kitchen") && guidance.contains("Budget is 8,000."));
        assert!(book.guidance("g1").unwrap().contains("press Add"));
    }

    #[test]
    fn a_saved_project_reads_back_and_an_unreadable_one_is_an_error() {
        let project = book().get("kitchen").unwrap().clone();
        let row = project.row().unwrap();
        assert_eq!(Project::from_row(&row.record_json).unwrap(), project);
        assert!(Project::from_row("{}").is_err());
        // A record from before later fields existed still opens.
        let old = r#"{"id":"p","revision":1,"name":"Old","created_at":1,"updated_at":1}"#;
        assert_eq!(Project::from_row(old).unwrap().chats.len(), 0);
    }

    #[test]
    fn the_window_ignores_an_older_copy_and_leaves_a_deleted_project() {
        let mut book = book();
        let mut state = ProjectsState {
            open: Some("kitchen".into()),
            ..ProjectsState::default()
        };
        state.apply(&ProjectEvent::Loaded(book.all().to_vec()));
        let old = book.get("kitchen").unwrap().clone();
        let renamed = book.rename("kitchen", "New kitchen", NOW).unwrap();
        state.apply(&ProjectEvent::Changed(Box::new(renamed)));
        state.apply(&ProjectEvent::Changed(Box::new(old)));
        assert_eq!(state.opened().unwrap().name, "New kitchen");
        let deleted = book.delete("kitchen", NOW).unwrap();
        state.apply(&ProjectEvent::Changed(Box::new(deleted)));
        assert!(state.open.is_none());
        assert!(state.hides_chat("k1") && !state.hides_chat("g1"));
    }

    #[test]
    fn a_project_being_made_stays_open_while_another_one_changes() {
        let mut book = book();
        let mut state = ProjectsState::default();
        state.apply(&ProjectEvent::Loaded(book.all().to_vec()));
        // The window opens the new project before the answer comes back, and
        // a chat moving out of its old project is heard about first.
        state.open = Some("bathroom".into());
        let renamed = book.rename("kitchen", "Old kitchen", NOW).unwrap();
        state.apply(&ProjectEvent::Changed(Box::new(renamed)));
        assert_eq!(state.open.as_deref(), Some("bathroom"));
        let made = book.create("bathroom", "Bathroom", NOW).unwrap();
        state.apply(&ProjectEvent::Changed(Box::new(made)));
        assert_eq!(state.opened().unwrap().name, "Bathroom");
    }

    #[test]
    fn a_note_title_becomes_a_safe_file_name() {
        assert_eq!(
            note_file_name("Paint: which/colour?"),
            "Paint which colour.md"
        );
        assert_eq!(note_file_name(" ../.. "), "Note.md");
    }

    #[test]
    fn a_long_or_reserved_note_title_is_still_a_usable_file_name() {
        let name = note_file_name(&"🌹".repeat(80));
        assert!(name.len() <= 255, "{}", name.len());
        assert!(name.starts_with('🌹'));
        assert_eq!(note_file_name("con"), "Note con.md");
        assert_eq!(note_file_name("Com1"), "Note Com1.md");
        assert_eq!(note_file_name("Common"), "Common.md");
    }

    #[test]
    fn a_folder_added_again_after_it_left_every_chat_is_the_projects_own() {
        let folder = |shared| ProjectSource {
            path: "/home/ann/Tax".into(),
            kind: SourceKind::Folder,
            on: true,
            shared,
        };
        let mut book = ProjectBook::default();
        book.create("tax", "Tax", NOW).unwrap();
        book.add_sources("tax", None, vec![folder(true)], NOW)
            .unwrap();
        assert!(book.files_for(None).allows_root(Path::new("/home/ann/Tax")));
        // It was disconnected from every chat, then added to the project again.
        let again = book
            .add_sources("tax", None, vec![folder(false)], NOW)
            .unwrap();
        assert_eq!(again.sources.len(), 1);
        assert!(!again.sources[0].shared);
        assert!(!book.files_for(None).allows_root(Path::new("/home/ann/Tax")));
    }

    #[test]
    fn a_projects_folder_inside_a_connected_one_stays_out_of_other_chats() {
        let mut book = ProjectBook::default();
        book.create("kitchen", "Kitchen", NOW).unwrap();
        let folder = ProjectSource {
            path: "/home/ann/Documents/Kitchen".into(),
            kind: SourceKind::Folder,
            on: true,
            shared: false,
        };
        book.add_sources("kitchen", None, vec![folder], NOW)
            .unwrap();
        let ordinary = book.files_for(None);
        let documents = Path::new("/home/ann/Documents");
        assert!(!ordinary.allows(documents, "Kitchen/plans/plan.txt"));
        assert!(ordinary.allows(documents, "Letters/bank.txt"));
    }
}
