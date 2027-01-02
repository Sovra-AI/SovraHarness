//! What the UI asks for and hears back about groups, and the state the Groups
//! screens render. Copy here is plain words (Skills-page rule): "computer", not
//! "device"; "group", not "mesh".

use super::federated::{AnswerChoices, AnswerReady, AskRecord, FederatedSettings, GroupAnswer};
use super::files_and_projects::{LiveProjectState, SharedFile};
use super::fold::GroupState;
use super::keys::{ContentHash, DeviceId, GroupId, OpHash, PersonId};
use super::knowledge::{DetailStatus, SharedDetail};
use super::membership::Role;
use super::pairing::{InviteId, InviteKind, PairingStage, PairingStep, PendingInvite};
use super::shared_artifact::SharedArtifact;
use super::space::Space;
use super::wire::{Reachability, Route};
use crate::Timestamp;
use crate::artifacts::ArtifactKind;
use sha2::Digest as _;

/// Correlates a share request from a chat, library or phone with its outcome event.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct ShareRequestId(pub u64);

/// A request from the UI about groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupCommand {
    /// Explicitly bound to the reviewed audience, independent of the visible group.
    Project(Box<crate::projects::ProjectPublication>),
    /// Load this computer's group (if any) and its identity.
    Load,
    /// Start a new group with this computer as its first admin.
    Create {
        name: String,
        your_name: String,
        computer_name: String,
    },
    /// Show a QR code and link for another of *my* computers.
    InviteComputer,
    /// Show a QR code and link for a new person.
    InvitePerson {
        name: String,
        role: Role,
    },
    /// Same room, no camera: show a six-digit code instead (for this kind of invite).
    ShowShortCode {
        kind: InviteKind,
    },
    /// On the joining computer: a pasted or scanned link.
    Join {
        link: String,
        computer_name: String,
    },
    /// On the joining computer: the six digits shown on the other screen.
    JoinWithCode {
        code: String,
        computer_name: String,
    },
    /// "They match" / "They don't" on the emoji check.
    ConfirmCode {
        matches: bool,
    },
    CancelPairing,
    /// Show the link of an invite that is still waiting, again (and copy it).
    ShowInvite {
        id: InviteId,
    },
    /// Stop a waiting invite's link from working.
    CancelInvite {
        id: InviteId,
    },
    /// "Check now": catch up with the other computers straight away.
    CheckNow,
    /// Show another of this computer's groups. Every later command is for it.
    Switch {
        group: GroupId,
    },
    /// Show the start-or-join choice again, to be in one more group. The groups
    /// this computer is already in carry on in the background.
    StartAnother,
    /// Do `command` in `group` without showing that group: sharing from a chat
    /// into a group that is not the one on screen.
    In {
        group: GroupId,
        command: Box<Self>,
    },
    Rename {
        name: String,
    },
    ChangeRole {
        person: PersonId,
        role: Role,
    },
    RemoveComputer {
        device: DeviceId,
    },
    RemovePerson {
        person: PersonId,
    },
    /// Remove this person and all their computers; the sole person ends the group.
    Leave,
    /// Share a detail with the whole group, or (`with`) just one other person.
    Share {
        text: String,
        about: Vec<String>,
        with: Option<PersonId>,
    },
    /// Share a detail with one department only (its own lane and keys).
    ShareInDepartment {
        department: OpHash,
        text: String,
        about: Vec<String>,
    },
    /// Admins: create department `slug` or set its name and members.
    SetDepartment {
        slug: crate::swarm::department::DepartmentId,
        name: String,
        members: std::collections::BTreeSet<PersonId>,
    },
    /// Correct one or more shared details (settles a dispute when it names several).
    Correct {
        details: Vec<OpHash>,
        text: String,
    },
    /// "I agree" with someone else's detail.
    Agree {
        detail: OpHash,
    },
    /// Stop helpers using a detail; it stays in history.
    Withdraw {
        detail: OpHash,
    },
    /// Erase a detail's (or shared artifact's) words on every computer.
    Erase {
        detail: OpHash,
    },
    /// Turn federated recall on or off for this computer: answering others' helpers
    /// from this memory, and asking the group's computers when recalling. Only the
    /// switches are taken; ticks change through [`Self::SetAnswerDetail`] alone.
    SetFederated(FederatedSettings),
    /// "What may Family ask about?": list saved details, those with every word of
    /// `search` in them, going on from `after`.
    ListAnswerChoices {
        search: String,
        after: Option<crate::MemoryCursor>,
    },
    /// Tick one saved detail, so this group may ask about it, or untick it.
    SetAnswerDetail {
        id: crate::FactId,
        on: bool,
    },
    /// The person has read that answering now waits for them to tick something.
    AnswerNoticeRead,
    /// Turn work handoff on or off for this computer.
    SetWork(super::work::WorkSettings),
    /// "Help the group train": let this computer help, on its own, with training
    /// that someone in the group started with the group. Starts off and stays as
    /// set. Answering questions or lending an AI does not turn it on.
    SetTrainingHelp(bool),
    /// "Ask my group": search the memories of computers that answer, once, now.
    AskGroup {
        question: String,
    },
    /// Share a helper or schedule with the whole group, (`with`) one person, or an explicit `space`.
    ShareTemplate {
        template: super::template::Template,
        with: Option<PersonId>,
        space: Option<Space>,
        request_id: Option<ShareRequestId>,
    },
    /// Share a saved artifact with the whole group. `new_version_of` names the shared
    /// artifact it was copied from, so it becomes that artifact's newest version.
    ShareArtifact {
        title: String,
        kind: ArtifactKind,
        language: String,
        content: String,
        new_version_of: Option<OpHash>,
        /// This computer's library id for it, so later edits find their way back.
        local_id: String,
        /// Just one other person instead of the whole group. A new version always
        /// stays in its original's space.
        with: Option<PersonId>,
        /// Explicit audience (for group/pair/circle sharing). Takes precedence over `with`.
        space: Option<Space>,
        request_id: Option<ShareRequestId>,
    },
    /// Share a local file by chunking and encrypting it into content-addressed blobs.
    ShareFile {
        path: String,
        file_name: String,
        mime_type: String,
        caption: String,
        space: Space,
        request_id: Option<ShareRequestId>,
    },
    /// Decrypt and save a shared file locally. With a `target_path`, the exact place the
    /// person picked in the system's save dialog, which already asked about a file
    /// there, that file is replaced. Without one it goes to Downloads and never
    /// replaces a file: a name that is taken gets the next free one.
    SaveFileLocally {
        id: OpHash,
        target_path: Option<String>,
    },
    /// Fetch missing encrypted chunks for a shared file from online group peers.
    FetchFile {
        id: OpHash,
    },
    /// Share a project live with `space`, and keep sharing what changes in it. What goes
    /// is the saved project itself, never words given here.
    ShareProjectLive {
        project_id: String,
        space: Space,
        /// What was ticked. The default sends neither meetings nor archived tasks.
        choice: crate::projects::LiveChoice,
        /// The version of the project the person read through. Nothing is sent when it
        /// has changed since.
        reviewed: Option<u64>,
        request_id: Option<ShareRequestId>,
    },
    /// Copy a live shared project into this computer's projects, or bring the copy up to
    /// date. A group can hold the same project for different people, so `space` says which.
    JoinLiveProject {
        group: GroupId,
        space: Space,
        project_uid: String,
    },
    /// Fetch a shared trained model announced in `group`.
    DownloadModel {
        group: GroupId,
        model: ContentHash,
    },
    /// "Use my own relay": the address typed, checked by `group::check_relay`.
    /// Empty goes back to the standard relays. Kept for this computer, every group.
    SetRelay {
        relay: String,
    },
}

impl GroupCommand {
    /// Whether this is about one group and does not say which. Whoever sends it names the
    /// group with [`Self::In`]: a computer can be in several, and the one on screen can
    /// have changed since a button was pressed.
    pub const fn needs_a_group(&self) -> bool {
        match self {
            Self::InviteComputer
            | Self::InvitePerson { .. }
            | Self::ShowShortCode { .. }
            | Self::ShowInvite { .. }
            | Self::CancelInvite { .. }
            | Self::CheckNow
            | Self::Rename { .. }
            | Self::ChangeRole { .. }
            | Self::RemoveComputer { .. }
            | Self::RemovePerson { .. }
            | Self::Leave
            | Self::Share { .. }
            | Self::ShareInDepartment { .. }
            | Self::SetDepartment { .. }
            | Self::Correct { .. }
            | Self::Agree { .. }
            | Self::Withdraw { .. }
            | Self::Erase { .. }
            | Self::SetFederated(_)
            | Self::ListAnswerChoices { .. }
            | Self::SetAnswerDetail { .. }
            | Self::AnswerNoticeRead
            | Self::SetWork(_)
            | Self::SetTrainingHelp(_)
            | Self::AskGroup { .. }
            | Self::ShareTemplate { .. }
            | Self::ShareArtifact { .. }
            | Self::ShareFile { .. }
            | Self::SaveFileLocally { .. }
            | Self::FetchFile { .. }
            | Self::ShareProjectLive { .. } => true,
            // These say which group, are about this computer, or start a group.
            Self::In { .. }
            | Self::Switch { .. }
            | Self::Project(_)
            | Self::JoinLiveProject { .. }
            | Self::DownloadModel { .. }
            | Self::Load
            | Self::SetRelay { .. }
            | Self::StartAnother
            | Self::Create { .. }
            | Self::Join { .. }
            | Self::JoinWithCode { .. }
            // A computer that is joining has no group yet.
            | Self::ConfirmCode { .. }
            | Self::CancelPairing => false,
        }
    }
}

/// Something went wrong, in words a person can act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupProblem {
    /// The OS keychain is unavailable, so this computer has no safe identity.
    NoKeychain,
    /// The group network could not start on this computer (the log says why).
    NoNetwork,
    /// The other computer could not be reached (offline, or the network blocks it).
    Unreachable,
    InviteExpired,
    InviteUsed,
    /// The link or code is not valid.
    BadInvite,
    NotAllowed,
    LastAdmin,
    /// Anything else, already phrased for people.
    Other(String),
}

impl GroupProblem {
    pub fn message(&self) -> &str {
        match self {
            Self::NoKeychain => {
                "Sovra keeps this computer's group key in the computer's own password store (Keychain on a Mac, Credential Manager on Windows, the keyring on Linux), and it isn't available right now. Unlock it or turn it on, then press Try again."
            }
            Self::NoNetwork => {
                "Groups couldn't start their connection on this computer. Check the internet is on, then press Try again."
            }
            Self::Unreachable => {
                "Couldn't reach the other computer. Check both are online and try again."
            }
            Self::InviteExpired => "That invite has expired. Make a new one.",
            Self::InviteUsed => "That invite was already used. Make a new one.",
            Self::BadInvite => "That link or code isn't right. Check it, or make a new one.",
            Self::NotAllowed => "Only an admin can do that.",
            Self::LastAdmin => {
                "A group needs at least one admin. Make someone else an admin first."
            }
            Self::Other(text) => text,
        }
    }
}

/// A notification from the runtime about groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupEvent {
    /// Projects in all memberships, even while another group is selected.
    ProjectGroups(Vec<crate::projects::ProjectGroup>),
    ProjectResult {
        group: GroupId,
        id: String,
        result: Result<(), GroupProblem>,
    },
    Loaded {
        this_computer: DeviceId,
        group: Option<GroupState>,
    },
    /// The roster changed (here or on another computer).
    Changed(GroupState),
    InviteReady {
        link: String,
        expires_at: Timestamp,
        /// The link as a scannable code (rows of dark modules); empty when unavailable.
        qr: Vec<Vec<bool>>,
    },
    ShortCodeReady {
        code: String,
        expires_at: Timestamp,
    },
    Pairing(PairingStep),
    /// Everything shared in the group, newest first (usable and historical).
    Knowledge(Vec<SharedDetail>),
    /// Every shared artifact version, latest versions first.
    Artifacts(Vec<SharedArtifact>),
    /// Every shared helper and schedule, latest versions first.
    Templates(Vec<super::template::SharedTemplate>),
    /// Every shared chunked file, latest versions first.
    Files(Vec<SharedFile>),
    /// Live shared projects folded by causal LWW-element-set rules.
    LiveProjects(Vec<LiveProjectState>),
    /// Download/upload progress (0..=100) for a shared file.
    FileProgress {
        id: OpHash,
        percent: u8,
    },
    /// A shared file was saved on this computer, and where.
    FileSaved {
        id: OpHash,
        saved: super::saved_file::SavedFile,
    },
    /// This computer's federated recall choices and the questions it answered lately.
    Federated {
        settings: FederatedSettings,
        recent: Vec<AskRecord>,
    },
    /// How many ticked details `group` could be answered with right now.
    AnswerReady {
        group: GroupId,
        ready: AnswerReady,
    },
    /// Saved details to tick, for the list that asked.
    AnswerChoices(Box<AnswerChoices>),
    /// When this computer last heard from each other computer in the group.
    Presence(std::collections::BTreeMap<DeviceId, Timestamp>),
    /// This computer's work-handoff choices and the jobs it ran for others lately.
    Work {
        settings: super::work::WorkSettings,
        recent: Vec<super::work::WorkRecord>,
    },
    /// Whether this computer helps the group's training runs. Starts off.
    TrainingHelp(bool),
    /// What the group's computers answered to an "Ask my group" question.
    Answers {
        question: String,
        answers: Vec<GroupAnswer>,
    },
    /// Every group this computer is in, and which one is on screen.
    Memberships(Vec<GroupSummary>),
    /// Something this computer shared was saved in `group` and is on its way to
    /// the others. Said whichever group is on screen.
    Shared {
        group: GroupId,
        group_name: String,
        request_id: Option<ShareRequestId>,
    },
    /// A correlated share request failed.
    ShareFailed {
        request_id: ShareRequestId,
        group: Option<GroupId>,
        problem: GroupProblem,
    },
    /// How this computer is connected: its reach and the way to each computer.
    Network(GroupNetwork),
    /// Invites made here that nobody has used yet.
    Invites(Vec<PendingInvite>),
    /// Joining by link: the inviting computer has not answered yet and this one
    /// keeps trying. `None` once it stops.
    JoinWaiting(Option<JoinWaiting>),
    /// This computer was removed from, or left, its group.
    LeftGroup,
    Problem(GroupProblem),
    /// Groups cannot start on this computer at all, and why. The page says so
    /// instead of "Getting your group ready…"; `Load` tries again.
    Unavailable(GroupProblem),
    /// This computer's audit history: what it shared and gave out, re-checked.
    Audit(crate::swarm::audit::AuditSummary),
    /// The relay this computer uses: its own (`Some`), or the standard ones.
    Relay(Option<String>),
}

/// One of this computer's groups, for the list to switch between them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupSummary {
    pub group: GroupId,
    pub name: String,
    pub people: usize,
    /// Who this computer's person is in that group.
    pub you: String,
    /// The group the Groups page is showing.
    pub shown: bool,
    /// Notes and documents that arrived since this group was last on screen.
    pub new: usize,
    /// This computer's person's current role in that group.
    pub role: Role,
    /// True when this computer's person may share into that group.
    pub can_share: bool,
    /// True when this computer has "use group AI" turned on for this group.
    pub can_borrow_ai: bool,
    /// Other computers currently seen within the online window.
    pub online_peers: usize,
    /// Total other computers in that group.
    pub total_peers: usize,
    /// Smaller circles (departments) this person belongs to.
    pub circles: Vec<(OpHash, String)>,
    /// Other people in the group, sorted by name, for "Just <Name>" sharing.
    pub others: Vec<(PersonId, String)>,
}

/// How something the person made can be shared from its own page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareOffer {
    /// In no group, or in none this person may add to.
    Nothing,
    /// There is one group, so one press is enough.
    OnePress(GroupId),
    /// There are more. Which one is never guessed.
    Choose,
}

/// Kind of item shown in the unified Shared feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupFeedKind {
    Note,
    File,
    Artifact,
    Project,
    Helper,
    Skill,
    Schedule,
    Model,
}

/// Filter pill for the unified Shared feed.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum FeedFilter {
    #[default]
    All,
    Notes,
    FilesAndDocs,
    Projects,
    HelpersAndSkills,
}

impl FeedFilter {
    pub const fn matches(self, kind: GroupFeedKind) -> bool {
        match self {
            Self::All => true,
            Self::Notes => matches!(kind, GroupFeedKind::Note),
            Self::FilesAndDocs => matches!(kind, GroupFeedKind::File | GroupFeedKind::Artifact),
            Self::Projects => matches!(kind, GroupFeedKind::Project),
            Self::HelpersAndSkills => matches!(
                kind,
                GroupFeedKind::Helper
                    | GroupFeedKind::Skill
                    | GroupFeedKind::Schedule
                    | GroupFeedKind::Model
            ),
        }
    }
}

/// One row in the unified Shared feed, combining notes, files, docs, projects and templates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupFeedItem {
    pub id: String,
    pub op: Option<OpHash>,
    pub kind: GroupFeedKind,
    pub title: String,
    pub preview: String,
    pub shared_by: String,
    pub shared_at: Timestamp,
    pub space: Space,
    pub status: Option<DetailStatus>,
    pub from_former_member: bool,
    pub disputed: bool,
    pub agreed_count: usize,
    pub file_progress: Option<u8>,
}

impl GroupSummary {
    /// "Family · 4 people", or "Family · 4 people · 2 new", for a button.
    pub fn label(&self) -> String {
        let size = format!(
            "{} · {} {}",
            self.name,
            self.people,
            if self.people == 1 { "person" } else { "people" }
        );
        if self.new == 0 {
            size
        } else {
            format!("{size} · {} new", self.new)
        }
    }

    /// What a screen reader says for the button that opens this group.
    pub fn spoken(&self) -> String {
        match (self.shown, self.new) {
            (true, _) => format!("{}, the group you are looking at", self.name),
            (false, 0) => format!("Open the group {}", self.name),
            (false, 1) => format!("Open the group {}. 1 new thing was shared there", self.name),
            (false, new) => format!(
                "Open the group {}. {new} new things were shared there",
                self.name
            ),
        }
    }
}

/// How this computer is connected to its group right now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GroupNetwork {
    pub reach: Reachability,
    /// How messages reach each computer this one has an open connection to.
    pub routes: std::collections::BTreeMap<DeviceId, Route>,
    /// When this computer last finished catching up with the others.
    pub checked_at: Option<Timestamp>,
    /// Catching up right now.
    pub checking: bool,
}

impl GroupNetwork {
    /// "Last checked a moment ago." for the Groups page.
    pub fn checked_label(&self, now: Timestamp) -> String {
        if self.checking {
            return "Checking now…".to_owned();
        }
        let Some(at) = self.checked_at else {
            return "Not checked yet.".to_owned();
        };
        let minutes = now.0.saturating_sub(at.0).max(0) / 60_000;
        match minutes {
            0 => "Last checked a moment ago.".to_owned(),
            1 => "Last checked a minute ago.".to_owned(),
            minutes if minutes < 60 => format!("Last checked {minutes} minutes ago."),
            _ => "Last checked over an hour ago.".to_owned(),
        }
    }
}

/// Joining by link while the inviting computer is not answering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinWaiting {
    pub group_name: String,
    pub inviter_name: String,
    /// How many times this computer has tried so far.
    pub tries: u32,
    /// How many other admin computers the link named, which can let this one in
    /// too while the inviter's is off.
    pub backups: usize,
}

impl JoinWaiting {
    /// What to tell the person while this computer keeps trying.
    pub fn message(&self) -> String {
        let who = if self.inviter_name.trim().is_empty() {
            "the person who invited you".to_owned()
        } else {
            self.inviter_name.trim().to_owned()
        };
        let group = if self.group_name.trim().is_empty() {
            "the group".to_owned()
        } else {
            format!("“{}”", self.group_name.trim())
        };
        if self.backups == 0 {
            format!(
                "Waiting for {who}'s computer to answer. Ask {who} to switch it on and open Sovra. You'll join {group} by itself as soon as it answers, so you can leave this open."
            )
        } else {
            format!(
                "Waiting for {who}'s computer, or another admin's, to answer. Any of them can let you in: ask {who} or another admin of the group to open Sovra. You'll join {group} by itself as soon as one answers, so you can leave this open."
            )
        }
    }
}

/// One row of the roster screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonRow {
    pub person: PersonId,
    pub name: String,
    pub role: Role,
    pub role_label: &'static str,
    pub computers: Vec<ComputerRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputerRow {
    pub device: DeviceId,
    pub name: String,
    pub fingerprint: String,
    pub is_this_computer: bool,
    /// When this computer last heard from it (`None`: not since it started).
    pub last_seen: Option<Timestamp>,
    /// How messages reach it right now, when known.
    pub route: Option<Route>,
}

impl ComputerRow {
    pub fn is_online(&self, now: Timestamp) -> bool {
        self.last_seen
            .is_some_and(|seen| now.0.saturating_sub(seen.0) < ONLINE_WINDOW_MS)
    }

    /// "Online now · direct connection", or when it was last seen and that it
    /// will catch up.
    pub fn status(&self, now: Timestamp) -> String {
        let presence = presence_label(self.last_seen, now);
        if self.is_online(now) {
            match self.route {
                Some(route) => format!("{presence} · {}", route.label()),
                None => presence,
            }
        } else {
            format!("{presence} · it will catch up when it's back online")
        }
    }
}

/// A computer counts as online if it was heard from within this long (three sync
/// rounds, so one missed round does not flicker).
pub const ONLINE_WINDOW_MS: i64 = 60_000;

/// "Online now", "Seen 5 min ago" or "Not seen yet", for one computer.
pub fn presence_label(last_seen: Option<Timestamp>, now: Timestamp) -> String {
    let Some(seen) = last_seen else {
        return "Not seen since this computer started".to_owned();
    };
    let ago = now.0.saturating_sub(seen.0).max(0);
    if ago < ONLINE_WINDOW_MS {
        return "Online now".to_owned();
    }
    let minutes = ago / 60_000;
    if minutes < 60 {
        format!("Seen {minutes} min ago")
    } else if minutes < 48 * 60 {
        format!("Seen {} h ago", minutes / 60)
    } else {
        format!("Seen {} days ago", minutes / (24 * 60))
    }
}

/// Plain-word role names.
pub const fn role_label(role: Role) -> &'static str {
    match role {
        Role::Admin => "Admin — can add and remove people",
        Role::Member => "Member — can read and add",
        Role::Viewer => "Viewer — can read, can't add",
        Role::Contributor => "Contributor — can add, can't read the group's notes",
    }
}

/// The roles a person can be given, in the order the role picker shows them:
/// the everyday one first, then less, then more.
pub const ROLE_CHOICES: [Role; 4] = [Role::Member, Role::Viewer, Role::Contributor, Role::Admin];

/// One word for a role, for the role picker's buttons.
pub const fn role_name(role: Role) -> &'static str {
    match role {
        Role::Admin => "Admin",
        Role::Member => "Member",
        Role::Viewer => "Viewer",
        Role::Contributor => "Contributor",
    }
}

/// One plain sentence saying what a role lets someone do, under the role picker.
pub const fn role_explained(role: Role) -> &'static str {
    match role {
        Role::Admin => {
            "Can do everything a member can, and also invite people, remove people and change what they can do."
        }
        Role::Member => "Can read what the group shares and add their own notes.",
        Role::Viewer => {
            "Can read what the group shares, but can't add, agree with or correct anything. Good for someone who just needs to know."
        }
        Role::Contributor => {
            "Can add notes for the group, but can't read what the group shares, except things shared just with them. Good for a helper who only adds, like a babysitter. Things their computer already received stay on it."
        }
    }
}

/// The details a correction of `detail` replaces: the detail itself and, when
/// people disagree about it, every other version still in that disagreement, so
/// one correction settles it.
pub fn correction_targets(detail: &SharedDetail) -> Vec<OpHash> {
    let mut targets = vec![detail.id];
    if let DetailStatus::Disputed { with, .. } = &detail.status {
        targets.extend(with.iter().copied().filter(|other| *other != detail.id));
    }
    targets
}

/// The honest message before removing a computer.
pub fn removal_warning(computer_name: &str) -> String {
    format!(
        "{computer_name} will stop getting new memories and work. Things it already has stay on it. \
         Change anything sensitive it knew."
    )
}

/// Everything the Groups screens show. Built only by [`GroupsView::apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupsView {
    pub this_computer: Option<DeviceId>,
    pub group: Option<GroupState>,
    pub pairing: PairingStage,
    pub invite: Option<(String, Timestamp)>,
    /// The invite link as a scannable code.
    pub invite_qr: Vec<Vec<bool>>,
    pub short_code: Option<(String, Timestamp)>,
    pub problem: Option<GroupProblem>,
    pub loaded: bool,
    /// Why Groups cannot start on this computer, until a `Load` succeeds.
    pub unavailable: Option<GroupProblem>,
    /// This computer's own relay, when it uses one instead of the standard ones.
    pub relay: Option<String>,
    /// Shared details, newest first.
    pub knowledge: Vec<SharedDetail>,
    /// Shared artifact versions, latest versions first.
    pub artifacts: Vec<SharedArtifact>,
    /// Shared helpers and schedules, latest versions first.
    pub templates: Vec<super::template::SharedTemplate>,
    /// Shared chunked files, latest versions first.
    pub files: Vec<SharedFile>,
    /// Live shared projects, newest update first.
    pub live_projects: Vec<LiveProjectState>,
    /// Download/upload progress (0..=100) per shared file id.
    pub file_progress: std::collections::BTreeMap<OpHash, u8>,
    /// Where each shared file was last saved on this computer, since Sovra started.
    pub saved_files: std::collections::BTreeMap<OpHash, super::saved_file::SavedFile>,
    pub federated: FederatedSettings,
    /// Questions other helpers asked this computer, newest first.
    pub recent_asks: Vec<AskRecord>,
    /// What the group could be answered with; `None` until this computer has looked.
    pub answer_ready: Option<AnswerReady>,
    /// The list of saved details to tick, once it has been opened.
    pub answer_choices: Option<AnswerChoices>,
    /// The last "Ask my group" question and what came back.
    pub answers: Option<(String, Vec<GroupAnswer>)>,
    /// When this computer last heard from each other computer.
    pub last_seen: std::collections::BTreeMap<DeviceId, Timestamp>,
    pub work: super::work::WorkSettings,
    /// Chat jobs this computer answered for others, newest first.
    pub recent_work: Vec<super::work::WorkRecord>,
    /// "Help the group train": this computer helps the group's training runs on
    /// its own while it is idle. Starts off.
    pub training_help: bool,
    /// This computer's audit history. Kept when leaving a group: history is never lost.
    pub audit: crate::swarm::audit::AuditSummary,
    /// How this computer is connected.
    pub network: GroupNetwork,
    /// Invites made here that nobody has used yet, soonest to run out first.
    pub pending_invites: Vec<PendingInvite>,
    /// Joining by link and still waiting for the inviting computer.
    pub join_waiting: Option<JoinWaiting>,
    /// Good news worth saying once: this computer just joined, or someone else
    /// did. Stays until the person dismisses it or newer news replaces it.
    pub notice: Option<String>,
    /// Every group this computer is in, by name. The fields above describe the
    /// one marked `shown`; with none shown, the page is starting or joining one.
    pub memberships: Vec<GroupSummary>,
    pub project_groups: Vec<crate::projects::ProjectGroup>,
}

impl Default for GroupsView {
    fn default() -> Self {
        Self {
            this_computer: None,
            group: None,
            pairing: PairingStage::Idle,
            invite: None,
            invite_qr: Vec::new(),
            short_code: None,
            problem: None,
            loaded: false,
            unavailable: None,
            relay: None,
            knowledge: Vec::new(),
            artifacts: Vec::new(),
            templates: Vec::new(),
            files: Vec::new(),
            live_projects: Vec::new(),
            file_progress: std::collections::BTreeMap::new(),
            saved_files: std::collections::BTreeMap::new(),
            federated: FederatedSettings::default(),
            recent_asks: Vec::new(),
            answer_ready: None,
            answer_choices: None,
            answers: None,
            last_seen: std::collections::BTreeMap::new(),
            work: super::work::WorkSettings::default(),
            recent_work: Vec::new(),
            training_help: false,
            audit: crate::swarm::audit::AuditSummary::default(),
            network: GroupNetwork::default(),
            pending_invites: Vec::new(),
            join_waiting: None,
            notice: None,
            memberships: Vec::new(),
            project_groups: Vec::new(),
        }
    }
}

impl GroupsView {
    /// Pure reducer: the UI calls this for every [`GroupEvent`] and re-renders.
    pub fn apply(&mut self, event: GroupEvent) {
        match event {
            GroupEvent::Loaded {
                this_computer,
                group,
            } => {
                // The join just finished: say so, the page has changed under them.
                if let (None, Some(joined), PairingStage::Joined { .. }) =
                    (&self.group, &group, &self.pairing)
                {
                    self.notice = Some(format!(
                        "🎉 You're in. This computer is now part of “{}”.",
                        joined.name
                    ));
                }
                self.this_computer = Some(this_computer);
                self.group = group;
                self.loaded = true;
                self.unavailable = None;
                self.problem = None;
            }
            GroupEvent::Changed(state) => {
                let removed = self
                    .this_computer
                    .is_some_and(|me| self.group.is_some() && !state.admits(&me));
                if removed {
                    self.leave();
                } else {
                    if let Some(news) = self.arrivals(&state) {
                        self.notice = Some(news);
                    }
                    self.group = Some(state);
                }
            }
            GroupEvent::InviteReady {
                link,
                expires_at,
                qr,
            } => {
                self.invite = Some((link, expires_at));
                self.invite_qr = qr;
                self.short_code = None;
                // It worked: an earlier complaint no longer applies.
                self.problem = None;
                self.pairing = std::mem::replace(&mut self.pairing, PairingStage::Idle)
                    .advance(PairingStep::InviteShown { expires_at });
            }
            GroupEvent::ShortCodeReady { code, expires_at } => {
                self.short_code = Some((code, expires_at));
                self.problem = None;
                self.pairing = std::mem::replace(&mut self.pairing, PairingStage::Idle)
                    .advance(PairingStep::InviteShown { expires_at });
            }
            GroupEvent::Pairing(step) => {
                if matches!(step, PairingStep::PeerConnected) {
                    // A new try starts with a clean page.
                    self.problem = None;
                }
                let finished = matches!(
                    step,
                    PairingStep::Admitted { .. } | PairingStep::Failed(_) | PairingStep::Cancel
                );
                self.pairing =
                    std::mem::replace(&mut self.pairing, PairingStage::Idle).advance(step);
                if finished {
                    self.invite = None;
                    // The picture of the link goes with the link.
                    self.invite_qr.clear();
                    self.short_code = None;
                    self.join_waiting = None;
                }
            }
            GroupEvent::Knowledge(details) => self.knowledge = details,
            GroupEvent::Artifacts(artifacts) => self.artifacts = artifacts,
            GroupEvent::Templates(templates) => self.templates = templates,
            GroupEvent::Files(files) => self.files = files,
            GroupEvent::LiveProjects(projects) => self.live_projects = projects,
            GroupEvent::FileProgress { id, percent } => {
                self.file_progress.insert(id, percent.min(100));
                if percent < 100 {
                    // It is being saved again: what was said about the last time goes.
                    self.saved_files.remove(&id);
                }
            }
            GroupEvent::FileSaved { id, saved } => {
                self.saved_files.insert(id, saved);
            }
            GroupEvent::Federated { settings, recent } => {
                self.federated = settings;
                self.recent_asks = recent;
            }
            // Both name their group: what belongs to another one is never shown here.
            GroupEvent::AnswerReady { group, ready } => {
                if self.shows(&group) {
                    self.answer_ready = Some(ready);
                }
            }
            GroupEvent::AnswerChoices(found) => {
                if self.shows(&found.group) {
                    self.list_answer_choices(*found);
                }
            }
            GroupEvent::Answers { question, answers } => self.answers = Some((question, answers)),
            GroupEvent::Presence(last_seen) => self.last_seen = last_seen,
            GroupEvent::Work { settings, recent } => {
                self.work = settings;
                self.recent_work = recent;
            }
            GroupEvent::TrainingHelp(on) => self.training_help = on,
            GroupEvent::Memberships(memberships) => {
                // Another group came on screen: what was said about the last
                // one (a link, a problem, an answer) is not about this one.
                let shown = |list: &[GroupSummary]| {
                    list.iter()
                        .find(|group| group.shown)
                        .map(|group| group.group)
                };
                // Arriving in a group from the start-or-join page keeps what
                // that page just said ("You're in").
                let before = shown(&self.memberships);
                if before.is_some() && shown(&memberships) != before {
                    self.invite = None;
                    self.invite_qr.clear();
                    self.short_code = None;
                    self.pairing = PairingStage::Idle;
                    self.pending_invites.clear();
                    self.join_waiting = None;
                    self.answers = None;
                    self.answer_ready = None;
                    self.answer_choices = None;
                    self.problem = None;
                    self.notice = None;
                    self.last_seen.clear();
                    self.network.routes.clear();
                    self.network.checked_at = None;
                }
                self.memberships = memberships;
            }
            // The chat that shared it says so; the page shows the note itself.
            GroupEvent::Shared { .. }
            | GroupEvent::ShareFailed { .. }
            | GroupEvent::ProjectResult { .. } => {}
            GroupEvent::ProjectGroups(groups) => self.project_groups = groups,
            GroupEvent::Network(network) => self.network = network,
            GroupEvent::Invites(invites) => {
                // A link still on screen whose invite was used or cancelled would
                // only mislead: take it down with its invite.
                let gone = self.invite.as_ref().is_some_and(|(link, _)| {
                    super::link::JoinLink::parse(link, Timestamp(i64::MIN)).is_ok_and(|link| {
                        let id = InviteId(sha2::Sha256::digest(link.secret).into());
                        !invites.iter().any(|invite| invite.id == id)
                    })
                });
                if gone {
                    self.invite = None;
                    self.invite_qr.clear();
                    if matches!(self.pairing, PairingStage::ShowingInvite { .. }) {
                        self.pairing = PairingStage::Idle;
                    }
                }
                self.pending_invites = invites;
            }
            GroupEvent::JoinWaiting(waiting) => self.join_waiting = waiting,
            GroupEvent::LeftGroup => self.leave(),
            GroupEvent::Problem(problem) => self.problem = Some(problem),
            GroupEvent::Unavailable(problem) => {
                self.project_groups.clear();
                self.unavailable = Some(problem);
                // The page says what is wrong instead of waiting for ever.
                self.loaded = false;
            }
            GroupEvent::Audit(summary) => self.audit = summary,
            GroupEvent::Relay(relay) => self.relay = relay,
        }
    }

    fn shows(&self, group: &GroupId) -> bool {
        self.group
            .as_ref()
            .is_some_and(|shown| shown.group == *group)
    }

    fn list_answer_choices(&mut self, found: AnswerChoices) {
        match &mut self.answer_choices {
            Some(listed) if found.further && listed.search == found.search => {
                for choice in found.choices {
                    if !listed.choices.iter().any(|known| known.id == choice.id) {
                        listed.choices.push(choice);
                    }
                }
                listed.next = found.next;
                listed.failed = found.failed;
            }
            // More of a list that has been replaced since: not wanted any more.
            _ if found.further => {}
            listed => *listed = Some(found),
        }
    }

    /// What the group may be answered with, for the line under **Answer questions
    /// from my group**.
    pub fn answer_line(&self) -> String {
        let name = self
            .group
            .as_ref()
            .map_or("your group", |group| group.name.as_str());
        let on = self.federated.answer;
        match self.answer_ready {
            None => format!("{name} can only ask about saved details you tick."),
            Some(AnswerReady { paused: true, .. }) if on => {
                "Nothing is answered while remembering is off.".to_owned()
            }
            Some(AnswerReady { details: 0, .. }) if on => {
                format!("Sovra has nothing to answer with yet. Choose what {name} may ask about.")
            }
            Some(AnswerReady { details: 0, .. }) => {
                format!("{name} can only ask about saved details you tick. None are ticked.")
            }
            Some(AnswerReady { details, .. }) => {
                let count = if details == 1 {
                    "1 detail".to_owned()
                } else {
                    format!("{details} details")
                };
                if on {
                    format!("{name} can ask about {count} you ticked.")
                } else {
                    format!("{count} ticked for {name}. Nothing is answered while this is off.")
                }
            }
        }
    }

    /// Said once to someone who had answering on when it still used everything.
    pub fn answer_notice(&self) -> Option<String> {
        let group = self.group.as_ref()?;
        self.federated.waits_for_ticks().then(|| {
            format!(
                "Sovra has stopped answering questions from {} until you choose what it may say. It used to answer from everything it remembers about you. Now it only uses saved details you tick.",
                group.name
            )
        })
    }

    fn leave(&mut self) {
        if let Some(group) = self.group.take() {
            self.project_groups
                .retain(|item| item.audience.id != group.group);
        }
        self.knowledge.clear();
        self.artifacts.clear();
        self.templates.clear();
        self.files.clear();
        self.live_projects.clear();
        self.file_progress.clear();
        self.saved_files.clear();
        self.recent_asks.clear();
        // The choices belonged to that group; the next one starts with its own.
        self.federated = FederatedSettings::default();
        self.work = super::work::WorkSettings::default();
        self.training_help = false;
        self.answer_ready = None;
        self.answer_choices = None;
        self.answers = None;
        self.last_seen.clear();
        self.recent_work.clear();
        self.invite = None;
        self.invite_qr.clear();
        self.short_code = None;
        self.pairing = PairingStage::Idle;
        self.pending_invites.clear();
        self.join_waiting = None;
        self.notice = None;
        self.network.routes.clear();
        self.network.checked_at = None;
    }

    /// Who is in `next` that was not in the group a moment ago, as one sentence.
    /// `None` when nobody new arrived, or this computer was not in a group yet.
    fn arrivals(&self, next: &GroupState) -> Option<String> {
        let before = self.group.as_ref()?;
        let known = |device: &DeviceId| {
            before
                .people
                .values()
                .any(|member| member.devices.contains_key(device))
        };
        let news: Vec<String> = next
            .people
            .values()
            .flat_map(|member| {
                let new_person = !before.people.contains_key(&member.person);
                member
                    .devices
                    .iter()
                    .filter(|(device, _)| !known(device) && Some(**device) != self.this_computer)
                    .map(move |(_, entry)| {
                        if new_person {
                            format!("{} joined the group on “{}”", member.name, entry.name)
                        } else {
                            format!(
                                "“{}” was added as another of {}'s computers",
                                entry.name, member.name
                            )
                        }
                    })
            })
            .collect();
        (!news.is_empty()).then(|| format!("🎉 {}.", news.join(", and ")))
    }

    /// Other computers in the group: how many are online now, and how many there are.
    pub fn others_online(&self, now: Timestamp) -> (usize, usize) {
        // Counted straight off the roster: this runs on every draw of the group's
        // header, and building the whole People list for two numbers is not worth it.
        let me = self.this_computer;
        let (mut online, mut total) = (0, 0);
        for device in self
            .group
            .iter()
            .flat_map(|group| group.people.values())
            .flat_map(|member| member.devices.keys())
            .filter(|device| Some(**device) != me)
        {
            total += 1;
            if self
                .last_seen
                .get(device)
                .is_some_and(|seen| now.0.saturating_sub(seen.0) < ONLINE_WINDOW_MS)
            {
                online += 1;
            }
        }
        (online, total)
    }

    /// One line under the group's name: who is reachable right now.
    pub fn connection_summary(&self, now: Timestamp) -> String {
        let (online, total) = self.others_online(now);
        match (self.network.reach, total) {
            (Reachability::Offline, _) => {
                "This computer is offline. Your group will catch up when the internet is back."
                    .to_owned()
            }
            (_, 0) => "No other computers yet. Invite someone to get going.".to_owned(),
            (_, 1) if online == 1 => "The other computer is online now.".to_owned(),
            (_, 1) => {
                "The other computer isn't online now. It will catch up when it is.".to_owned()
            }
            (_, total) if online == total => format!("All {total} other computers are online now."),
            (_, total) if online == 0 => format!(
                "None of the {total} other computers are online now. They will catch up when they are."
            ),
            (_, total) => format!("{online} of the {total} other computers are online now."),
        }
    }

    /// This computer's person in the group, if any.
    pub fn my_person(&self) -> Option<PersonId> {
        let me = self.this_computer?;
        self.group
            .as_ref()?
            .owner_of(&me)
            .map(|member| member.person)
    }

    /// Everyone else in the group, by name, for "Just Dad" choices.
    pub fn others(&self) -> Vec<(PersonId, String)> {
        let me = self.my_person();
        let mut others: Vec<(PersonId, String)> = self
            .group
            .iter()
            .flat_map(|group| group.people.values())
            .filter(|member| Some(member.person) != me)
            .map(|member| (member.person, member.name.clone()))
            .collect();
        others.sort_by_cached_key(|a| a.1.to_lowercase());
        others
    }

    /// "Just you and Dad" for something in a two-person space; `None` for the group.
    pub fn space_label(&self, space: &Space) -> Option<String> {
        if let Space::Department { id } = space {
            let name = self
                .group
                .as_ref()
                .and_then(|group| group.departments.get(id))
                .map_or_else(|| "a department".to_owned(), |d| d.name.clone());
            return Some(format!("Just {name}"));
        }
        let me = self.my_person()?;
        let other = space.other(&me)?;
        let name = self
            .group
            .as_ref()
            .and_then(|group| group.people.get(&other))
            .map_or_else(
                || "someone who left".to_owned(),
                |member| member.name.clone(),
            );
        Some(format!("Just you and {name}"))
    }

    /// The departments this computer's person is in now, by name.
    pub fn my_departments(&self) -> Vec<(OpHash, String)> {
        match (self.my_person(), self.group.as_ref()) {
            (Some(me), Some(group)) => group
                .departments_of(&me)
                .into_iter()
                .map(|(id, d)| (id, d.name.clone()))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The role of this computer's person, if it is in a group.
    pub fn my_role(&self) -> Option<Role> {
        let me = self.this_computer?;
        self.group.as_ref()?.role_of(&me)
    }

    pub fn can_manage(&self) -> bool {
        self.my_role().is_some_and(Role::manages)
    }

    /// Whether this computer's person may add to the group: share, agree, correct.
    pub fn can_add(&self) -> bool {
        self.my_role().is_some_and(Role::writes)
    }

    /// What this computer's person can't do here, said once at the top of the
    /// notes page; `None` for members and admins.
    pub fn role_notice(&self) -> Option<&'static str> {
        match self.my_role()? {
            Role::Admin | Role::Member => None,
            Role::Viewer => Some(
                "You're a viewer in this group: you can read what's shared, but not add to it. An admin can change that on the People page.",
            ),
            Role::Contributor => Some(
                "You're a contributor in this group: you can add notes for everyone, but the group's notes stay hidden from you, except things shared just with you. An admin can change that on the People page.",
            ),
        }
    }

    /// Show "Add a second admin so you're never locked out."
    pub fn show_second_admin_banner(&self) -> bool {
        self.can_manage()
            && self
                .group
                .as_ref()
                .is_some_and(GroupState::needs_second_admin)
    }

    /// Roster rows, admins first, then by name; this computer's person first among equals.
    pub fn rows(&self) -> Vec<PersonRow> {
        let Some(group) = &self.group else {
            return Vec::new();
        };
        let me = self.this_computer;
        let mut rows: Vec<PersonRow> = group
            .people
            .values()
            .map(|member| PersonRow {
                person: member.person,
                name: member.name.clone(),
                role: member.role,
                role_label: role_label(member.role),
                computers: member
                    .devices
                    .iter()
                    .map(|(device, entry)| ComputerRow {
                        device: *device,
                        name: entry.name.clone(),
                        fingerprint: device.fingerprint(),
                        is_this_computer: Some(*device) == me,
                        last_seen: self.last_seen.get(device).copied(),
                        route: self.network.routes.get(device).copied(),
                    })
                    .collect(),
            })
            .collect();
        // One lowercase name per person, not two per comparison. Stable, as before.
        rows.sort_by_cached_key(|row| {
            let mine = row.computers.iter().any(|c| c.is_this_computer);
            (std::cmp::Reverse(row.role), !mine, row.name.to_lowercase())
        });
        rows
    }
}

/// A group with more people than this gets a box to find one by name.
pub const FIND_PEOPLE_FROM: usize = 8;
/// A group with more notes than this gets a box to search them.
pub const FIND_NOTES_FROM: usize = 8;
/// How many notes the page shows before "Show more".
pub const NOTES_PAGE: usize = 20;

/// The words typed into a find box, lowercased once for the whole list.
fn wanted_words(wanted: &str) -> Vec<String> {
    wanted.split_whitespace().map(str::to_lowercase).collect()
}

/// Whether `text` holds every one of `words` (any case, any order).
fn holds(text: &str, words: &[String]) -> bool {
    let text = text.to_lowercase();
    words.iter().all(|word| text.contains(word.as_str()))
}

/// Whether every one of `words` is in at least one of `fields` (any case, any
/// order). Fields are read one at a time and only until every word is found, so
/// nothing is joined together first.
fn held_across<'a>(fields: impl IntoIterator<Item = &'a str>, words: &[String]) -> bool {
    let mut missing: Vec<&str> = words.iter().map(String::as_str).collect();
    for field in fields {
        if missing.is_empty() {
            break;
        }
        let field = field.to_lowercase();
        missing.retain(|word| !field.contains(word));
    }
    missing.is_empty()
}

impl GroupsView {
    /// The people whose name, or one of whose computers, matches what was typed,
    /// each with its place in [`Self::rows`]. Everyone when nothing is typed.
    pub fn people_matching(&self, wanted: &str) -> Vec<(usize, PersonRow)> {
        let words = wanted_words(wanted);
        self.rows()
            .into_iter()
            .enumerate()
            .filter(|(_, row)| {
                words.is_empty()
                    || holds(&row.name, &words)
                    || row
                        .computers
                        .iter()
                        .any(|computer| holds(&computer.name, &words))
            })
            .collect()
    }

    /// The places in [`Self::knowledge`] of the notes that match what was typed:
    /// their words, who shared them, or what they are about. All of them when
    /// nothing is typed. Newest first, as the list is kept.
    pub fn notes_matching(&self, wanted: &str) -> Vec<usize> {
        let words = wanted_words(wanted);
        if words.is_empty() {
            // This runs on every draw of the page: an empty box reads no note.
            return (0..self.knowledge.len()).collect();
        }
        self.knowledge
            .iter()
            .enumerate()
            .filter(|(_, detail)| {
                held_across(
                    [
                        detail.text.as_str(),
                        detail.shared_by.as_str(),
                        detail.computer.as_str(),
                    ]
                    .into_iter()
                    .chain(detail.about.iter().map(String::as_str)),
                    &words,
                )
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// The groups to offer when sharing from a chat: every group this computer
    /// is in, the one on screen first.
    pub fn groups_to_share_with(&self) -> Vec<GroupSummary> {
        let mut groups = self.memberships.clone();
        groups.sort_by_key(|group| (!group.can_share, !group.shown));
        groups
    }

    /// The group something goes to when nobody has chosen one: the one it is for already,
    /// or the only one there is. `None` when somebody has to choose first. The group on
    /// screen is no reason, because it is only the one that was looked at last.
    pub fn certain_group(&self, its_own: Option<GroupId>) -> Option<GroupId> {
        match (its_own, self.memberships.as_slice()) {
            (Some(own), all) => (all
                .iter()
                .any(|group| group.group == own && group.can_share))
            .then_some(own),
            (None, [only]) => Some(only.group),
            (None, _) => None,
        }
    }

    /// What a page can offer beside something the person made.
    pub fn share_offer(&self) -> ShareOffer {
        match self.memberships.as_slice() {
            [only] if only.can_share => ShareOffer::OnePress(only.group),
            [_, _, ..] if self.memberships.iter().any(|group| group.can_share) => {
                ShareOffer::Choose
            }
            _ => ShareOffer::Nothing,
        }
    }

    /// Unified reverse-chronological feed of notes, files, documents, live projects,
    /// helpers, skills and schedules filtered by `filter` and search words `query`.
    pub fn unified_feed(&self, filter: FeedFilter, query: &str) -> Vec<GroupFeedItem> {
        let words = wanted_words(query);
        let mut items: Vec<GroupFeedItem> = Vec::with_capacity(
            self.knowledge.len()
                + self.files.len()
                + self.artifacts.len()
                + self.live_projects.len()
                + self.templates.len(),
        );
        if filter.matches(GroupFeedKind::Note) {
            for detail in &self.knowledge {
                items.push(GroupFeedItem {
                    id: detail.id.to_hex(),
                    op: Some(detail.id),
                    kind: GroupFeedKind::Note,
                    title: String::new(),
                    preview: detail.text.clone(),
                    shared_by: detail.shared_by.clone(),
                    shared_at: detail.shared_at,
                    space: detail.space,
                    status: Some(detail.status.clone()),
                    from_former_member: detail.from_former_member,
                    disputed: matches!(detail.status, DetailStatus::Disputed { .. }),
                    agreed_count: detail.agreed_by.len(),
                    file_progress: None,
                });
            }
        }
        if filter.matches(GroupFeedKind::File) {
            for file in &self.files {
                items.push(GroupFeedItem {
                    id: file.id.to_hex(),
                    op: Some(file.id),
                    kind: GroupFeedKind::File,
                    title: file.manifest.file_name.clone(),
                    preview: file.caption.clone(),
                    shared_by: file.shared_by.clone(),
                    shared_at: file.shared_at,
                    space: file.space,
                    status: Some(file.status.clone()),
                    from_former_member: file.from_former_member,
                    disputed: matches!(file.status, DetailStatus::Disputed { .. }),
                    agreed_count: 0,
                    file_progress: self.file_progress.get(&file.id).copied(),
                });
            }
        }
        for artifact in &self.artifacts {
            let kind = if artifact.language == crate::projects::SHARED_PROJECT {
                GroupFeedKind::Project
            } else {
                GroupFeedKind::Artifact
            };
            if filter.matches(kind) {
                let preview: String = artifact.content.chars().take(180).collect();
                items.push(GroupFeedItem {
                    id: artifact.id.to_hex(),
                    op: Some(artifact.id),
                    kind,
                    title: artifact.title.clone(),
                    preview,
                    shared_by: artifact.shared_by.clone(),
                    shared_at: artifact.shared_at,
                    space: artifact.space,
                    status: Some(artifact.status.clone()),
                    from_former_member: artifact.from_former_member,
                    disputed: matches!(artifact.status, DetailStatus::Disputed { .. }),
                    agreed_count: 0,
                    file_progress: None,
                });
            }
        }
        if filter.matches(GroupFeedKind::Project) {
            for project in &self.live_projects {
                items.push(GroupFeedItem {
                    id: project.project_uid.clone(),
                    op: Some(project.latest_op),
                    kind: GroupFeedKind::Project,
                    title: project.name.clone(),
                    preview: project.about.clone(),
                    shared_by: project.shared_by.clone(),
                    shared_at: project.updated_at,
                    space: project.space,
                    status: None,
                    from_former_member: project.from_former_member,
                    disputed: false,
                    agreed_count: 0,
                    file_progress: None,
                });
            }
        }
        for template in &self.templates {
            let kind = match &template.template {
                super::template::Template::Helper { .. } => GroupFeedKind::Helper,
                super::template::Template::Skill { .. } => GroupFeedKind::Skill,
                super::template::Template::Schedule { .. } => GroupFeedKind::Schedule,
            };
            if filter.matches(kind) {
                let preview: String = template.template.body().chars().take(180).collect();
                items.push(GroupFeedItem {
                    id: template.id.to_hex(),
                    op: Some(template.id),
                    kind,
                    title: template.template.name().to_owned(),
                    preview,
                    shared_by: template.shared_by.clone(),
                    shared_at: template.shared_at,
                    space: template.space,
                    status: Some(template.status.clone()),
                    from_former_member: template.from_former_member,
                    disputed: matches!(template.status, DetailStatus::Disputed { .. }),
                    agreed_count: 0,
                    file_progress: None,
                });
            }
        }
        if !words.is_empty() {
            items.retain(|item| {
                held_across(
                    [
                        item.title.as_str(),
                        item.preview.as_str(),
                        item.shared_by.as_str(),
                    ],
                    &words,
                )
            });
        }
        items.sort_by(|a, b| b.shared_at.cmp(&a.shared_at).then_with(|| a.id.cmp(&b.id)));
        items
    }
}

/// What sharing a piece of a chat into a group sends: a note when it is short
/// enough to be one, otherwise a document with its first line as the title.
/// `message` names the chat message, so sharing it twice is the same document.
pub fn share_from_chat(text: &str, message: &str) -> GroupCommand {
    let text = text.trim();
    if text.chars().count() <= super::knowledge::MAX_SHARED_DETAIL_CHARS {
        return GroupCommand::Share {
            text: text.to_owned(),
            about: Vec::new(),
            with: None,
        };
    }
    let first_line = text
        .lines()
        .map(|line| line.trim_matches(|c: char| c == '#' || c == '*' || c.is_whitespace()))
        .find(|line| !line.is_empty())
        .unwrap_or("Shared from a chat");
    let title: String = if first_line.chars().count() > 60 {
        format!("{}…", first_line.chars().take(59).collect::<String>())
    } else {
        first_line.to_owned()
    };
    GroupCommand::ShareArtifact {
        title,
        kind: ArtifactKind::Document,
        language: String::new(),
        content: text.to_owned(),
        new_version_of: None,
        local_id: format!("chat-{message}"),
        with: None,
        space: None,
        request_id: None,
    }
}

/// A personal memory reworded for the group: "the user" / "User" becomes the
/// sharer's name, so "User's dentist is Dr Patel" reaches others as
/// "Mum's dentist is Dr Patel". People still check the words before sharing.
pub fn shareable_text(statement: &str, your_name: &str) -> String {
    let name = your_name.trim();
    if name.is_empty() {
        return statement.trim().to_owned();
    }
    let mut out = String::with_capacity(statement.len());
    let mut rest = statement.trim();
    while !rest.is_empty() {
        let word_end = rest
            .find(|c: char| !c.is_alphanumeric())
            .unwrap_or(rest.len());
        if word_end == 0 {
            let c = rest.chars().next().expect("rest is not empty");
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let word = &rest[..word_end];
        let after = &rest[word_end..];
        // `get` never splits a character, so non-English words pass through safely.
        let the_user = word.eq_ignore_ascii_case("the")
            && after.starts_with(' ')
            && after
                .get(1..5)
                .is_some_and(|next| next.eq_ignore_ascii_case("user"))
            && after
                .get(5..)
                .is_some_and(|tail| !tail.starts_with(|c: char| c.is_alphanumeric()));
        if the_user {
            out.push_str(name);
            rest = &after[5..];
        } else if word.eq_ignore_ascii_case("user") {
            out.push_str(name);
            rest = after;
        } else {
            out.push_str(word);
            rest = after;
        }
    }
    out
}

/// Topics for a shared memory: its subjects, with "user" named, at most the limit.
pub fn shareable_topics(entities: &[String], your_name: &str) -> Vec<String> {
    let mut topics: Vec<String> = Vec::new();
    for entity in entities {
        let topic = if entity.trim().eq_ignore_ascii_case("user") {
            your_name.trim().to_owned()
        } else {
            entity.trim().to_owned()
        };
        if !topic.is_empty() && !topics.contains(&topic) {
            topics.push(topic);
        }
    }
    topics.truncate(super::knowledge::MAX_SHARED_TOPICS);
    topics
}
