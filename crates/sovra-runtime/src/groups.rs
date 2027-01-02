//! Groups: this computer's place in a group of people and their computers.
//!
//! Rules live in `sovra_core::group`; this module only does the IO around them:
//! signing with the transport's device key, saving the record, serving requests from
//! other computers, pushing new operations as soon as they exist, and syncing in the
//! background so a computer that was asleep catches up. Every local change is folded
//! *before* it is kept, so anything the rules reject is reported, never stored.
//! The shared state lock is never held across a network call.

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use async_channel::Sender;
use sovra_core::chat_group::{FromGroup, Lender, SeenBy};
use sovra_core::group::ContentHash;
use sovra_core::group::GossipHandler;
use sovra_core::group::check_template;
use sovra_core::group::{
    AskLimiter, AskRecord, Bytes, GroupCipher, OpHash, SharedHit, Space, check_ask,
    fold_space_with_membership, sealed_aad, spaces_of,
};
use sovra_core::group::{
    DeviceId, GroupCommand, GroupEvent, GroupGossip, GroupId, GroupNetwork, GroupProblem,
    GroupRecord, GroupState, GroupStore, GroupTransport, Invite, InviteBook, InviteId, InviteKind,
    JoinLink, JoinWaiting, KnowledgeBody, KnowledgeOp, KnowledgeRejection, KnowledgeView, LaneId,
    LinkError, MAX_REPLY_KNOWLEDGE_BYTES, MembershipBody, MembershipOp, PairingFailure,
    PairingStep, PeerAddress, PeerHandler, PeerRequest, PeerResponse, PersonId, RedeemError,
    Refusal, Rejection, ShareRequestId, SharedArtifact, SharedDetail, SharedFile,
    SignatureVerifier, Spawn, UnsignedOp, admits_request, authored_lane_digests, check_artifact,
    check_file_manifest, check_share, fold, invite_proof, join_transcript, joiner_person_id,
    take_within_budget, within_budget,
};
use sovra_core::group::{
    GroupNetworkSettings, SHORT_CODE_LIFETIME_MS, ShortCodeWindow, check_relay, code_hint,
    code_transcript, format_code, normalise_code, short_auth_string, short_code_secret,
};
use sovra_core::projects::{
    ProjectAudience, ProjectBook, ProjectGroup, ProjectPublication, SHARED_PROJECT,
};
use sovra_core::swarm::audit;
use sovra_core::swarm::ledger::{
    AuditEvent, AuditLedger, Cosignature, SignedCheckpoint, UnsignedEntry,
};
use sovra_core::{Event, Timestamp};
use tokio::sync::{Mutex, RwLock};

use crate::chat_group::Notes;

mod answering;
mod audit_fleet;
mod blobs;
mod files;
pub(crate) mod live_projects;
mod remote;
mod training;
pub(crate) use answering::AnswerMemory;
use audit_fleet::GroupFleetAudit;
use blobs::BlobStore;
use remote::PendingUpload;
pub(crate) use training::{BULKY, GroupTraining, PeerReply, QUICK, Standing};

/// Builds the transport once the runtime's reactor is running (iroh needs it). Fails
/// with what to tell the person: no keychain for the device key, or no network.
pub type TransportFuture =
    Pin<Box<dyn Future<Output = Result<Arc<dyn GroupTransport>, GroupProblem>> + Send>>;
/// Builds the transport on the relay this computer chose (`None`: the standard
/// relays). Called again after a failure, each time the screen asks to try again,
/// so unlocking the keychain and pressing Try again is enough.
pub type TransportFactory = Box<dyn Fn(Option<String>) -> TransportFuture + Send + Sync>;

/// Draws text as a scannable code (rows of dark modules). Supplied by the composition
/// root from the adapter that owns the QR library.
pub type QrEncoder = Arc<dyn Fn(&str) -> Vec<Vec<bool>> + Send + Sync>;

/// The adapters groups need, supplied by the composition root.
pub struct GroupServices {
    pub transport: TransportFactory,
    pub store: Arc<dyn GroupStore>,
    /// Turns invite links into QR codes; `None` shows the link only.
    pub qr: Option<QrEncoder>,
    /// A fixed AI to answer group members' work with (an always-on helper box, or a
    /// test). `None` answers with whichever AI this computer has selected.
    pub helper_model: Option<Arc<dyn sovra_core::group::WorkModel>>,
    /// Where further groups are kept, so this computer can be in several.
    /// `None` keeps it to the one group in `store`.
    pub more: Option<Arc<dyn sovra_core::group::GroupStores>>,
    /// Where this computer's group network choices (its own relay) are saved.
    /// `None` keeps them for this session only.
    pub network: Option<std::path::PathBuf>,
    /// Where detached encrypted ciphertexts and file chunks are kept.
    /// `None` keeps them in memory for this session (tests).
    pub blobs_dir: Option<std::path::PathBuf>,
    /// The person's Downloads folder, where shared files are saved.
    /// `None` saves only to a place the person picks.
    pub downloads: Option<std::path::PathBuf>,
}

impl std::fmt::Debug for GroupServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GroupServices").finish_non_exhaustive()
    }
}

/// How often a computer asks the others what it missed.
const SYNC_EVERY: Duration = Duration::from_secs(20);
/// A request to another computer gives up after this long.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Catching up may carry a megabyte of shared documents through a relay that
/// passes only tens of kilobytes a second. Giving up early would start the same
/// message again from nothing, for ever; a computer that has really gone is
/// noticed by the connection itself within seconds, long before this.
const SYNC_TIMEOUT: Duration = Duration::from_mins(5);
/// How long making a link waits for this computer to be reachable from far away,
/// so a link made straight after starting carries more than same-network addresses.
const REACHABLE_WAIT_MS: u64 = 3_000;
/// How long the first catch-up after starting waits for the internet.
const STARTUP_REACH_WAIT_MS: u64 = 5_000;
/// How often this computer looks at whether it can still be reached.
const REACH_WATCH_EVERY: Duration = Duration::from_secs(3);
/// Joining by link says "still trying" once an answer has taken this long. A
/// computer that is switched off is only given up on after about half a minute,
/// which is too long to leave someone looking at "Connecting…".
const JOIN_PATIENCE: Duration = Duration::from_secs(5);
/// How often a waiting join looks at whether it was stopped.
const JOIN_STOP_POLL: Duration = Duration::from_millis(250);
/// Joining by link keeps trying while the inviting computer does not answer:
/// these waits between tries, then the last one again and again.
const JOIN_RETRY_WAITS: [Duration; 4] = [
    Duration::from_secs(3),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(20),
];
/// Most catch-up rounds with one computer per sync; each round carries up to
/// `MAX_REPLY_KNOWLEDGE_BYTES`, so this bounds one sync at a few hundred megabytes.
const MAX_SYNC_ROUNDS: usize = 192;
/// How long a computer that could not read the short catch-up question (an
/// older Sovra) is sent the full list before being asked it again, in case it
/// has been updated meanwhile.
const ASK_OLDER_AGAIN_MS: i64 = 60 * 60 * 1000;

/// What the Groups screens show of the shared lane.
struct SharedNow {
    details: Vec<SharedDetail>,
    artifacts: Vec<SharedArtifact>,
    templates: Vec<sovra_core::group::SharedTemplate>,
    files: Vec<SharedFile>,
    live_projects: Vec<sovra_core::group::LiveProjectState>,
}

/// This computer's currently selected AI, for answering group members' chat jobs
/// (work handoff). Looked up per job so switching models takes effect at once.
pub(crate) type LocalModel = Arc<
    dyn Fn() -> Pin<Box<dyn Future<Output = Option<Arc<dyn sovra_core::group::WorkModel>>> + Send>>
        + Send
        + Sync,
>;

/// What helpers may read: the group's usable shared details, plus the way to ask the
/// group's computers (federated recall) and to answer them from this computer's memory.
#[derive(Clone, Default)]
pub(crate) struct GroupKnowledge(
    /// For each group this computer is in (by its place in the host): one view
    /// per space its person is in, the whole group first. Helpers read them all.
    Arc<RwLock<std::collections::BTreeMap<u64, VisibleGroup>>>,
    Arc<std::sync::RwLock<Option<AnswerMemory>>>,
    Arc<std::sync::RwLock<Option<LocalModel>>>,
    Arc<std::sync::RwLock<Option<crate::training::PeerInbox>>>,
    Arc<std::sync::RwLock<std::collections::BTreeMap<GroupId, std::sync::Weak<Groups>>>>,
    Arc<std::sync::RwLock<Option<std::sync::Weak<Host>>>>,
    /// Admitted devices per group slot, used to rebuild `7` whenever a roster changes.
    Arc<std::sync::RwLock<std::collections::BTreeMap<u64, BTreeSet<DeviceId>>>>,
    /// Flat cache of every device currently admitted to any group here (`Router::knows`).
    Arc<std::sync::RwLock<BTreeSet<DeviceId>>>,
);

struct VisibleGroup {
    name: String,
    id: String,
    /// The same folded views the group's own state holds: shared, not copied.
    views: Vec<Arc<KnowledgeView>>,
    members: std::collections::BTreeMap<PersonId, String>,
    departments: std::collections::BTreeMap<OpHash, String>,
}

/// Human-readable group + space label so cross-group recall distinguishes
/// whole-group notes from department or direct-pair lanes.
fn space_group_label(
    group_name: &str,
    space: Space,
    departments: &std::collections::BTreeMap<OpHash, String>,
) -> String {
    match space {
        Space::Group => group_name.to_owned(),
        Space::Department { id } => match departments.get(&id) {
            Some(dept) if !dept.trim().is_empty() => format!("{group_name} · {dept}"),
            _ => format!("{group_name} · Department"),
        },
        Space::Pair { .. } => format!("{group_name} · Direct"),
    }
}

mod knowledge_map;

#[cfg(test)]
impl GroupKnowledge {
    /// One list in each of the named groups, as if it had been shared there.
    pub(crate) async fn holding(lists: &[(GroupId, &str, &str)]) -> Self {
        let knowledge = Self::default();
        for (slot, (group, name, content)) in (0..).zip(lists) {
            let mut view = KnowledgeView::default();
            let id = OpHash(group.0);
            view.artifacts.insert(
                id,
                SharedArtifact {
                    id,
                    title: format!("{name} list"),
                    kind: sovra_core::artifacts::ArtifactKind::Checklist,
                    language: String::new(),
                    content: (*content).into(),
                    author: DeviceId([1; 32]),
                    person: None,
                    shared_by: "Somebody".into(),
                    computer: "Somewhere".into(),
                    shared_at: Timestamp(1),
                    replaces: Vec::new(),
                    status: sovra_core::group::DetailStatus::Current,
                    from_former_member: false,
                    origin: String::new(),
                    space: Space::Group,
                },
            );
            knowledge.0.write().await.insert(
                slot,
                VisibleGroup {
                    name: (*name).into(),
                    id: group.to_hex(),
                    views: vec![Arc::new(view)],
                    members: std::collections::BTreeMap::new(),
                    departments: std::collections::BTreeMap::new(),
                },
            );
        }
        knowledge
    }
}

impl GroupKnowledge {
    /// Where answers for a group come from: saved details by identity, no search.
    fn answer_memory(&self) -> Option<AnswerMemory> {
        self.1
            .read()
            .expect("local memory lock is never poisoned")
            .clone()
    }

    /// Whether the project with this id is shared with a group from here.
    pub(crate) async fn holds_project(&self, project: &str) -> bool {
        self.0
            .read()
            .await
            .values()
            .flat_map(|group| &group.views)
            .flat_map(|view| view.artifacts.values())
            .any(|item| {
                item.language == SHARED_PROJECT && item.origin == project && item.is_latest()
            })
    }

    fn group(&self, id: &GroupId) -> Option<Arc<Groups>> {
        self.4
            .read()
            .expect("group registry lock is never poisoned")
            .get(id)
            .and_then(std::sync::Weak::upgrade)
    }

    fn all_groups(&self) -> Vec<(GroupId, Arc<Groups>)> {
        self.4
            .read()
            .expect("group registry lock is never poisoned")
            .iter()
            .filter_map(|(id, weak)| weak.upgrade().map(|g| (*id, g)))
            .collect()
    }

    fn host(&self) -> Option<Arc<Host>> {
        self.5
            .read()
            .expect("group host lock is never poisoned")
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
    }

    fn set_admitted(&self, slot: u64, devices: BTreeSet<DeviceId>) {
        let mut by_slot = self
            .6
            .write()
            .expect("admitted-by-slot lock is never poisoned");
        if devices.is_empty() {
            by_slot.remove(&slot);
        } else {
            by_slot.insert(slot, devices);
        }
        let flat: BTreeSet<DeviceId> = by_slot
            .values()
            .flat_map(|set| set.iter().copied())
            .collect();
        drop(by_slot);
        *self
            .7
            .write()
            .expect("admitted cache lock is never poisoned") = flat;
    }

    fn knows(&self, device: &DeviceId) -> bool {
        self.7
            .read()
            .expect("admitted cache lock is never poisoned")
            .contains(device)
    }
    /// Adds the notes of one group to a turn that already reads personal memory, and
    /// of no other group. Turns without a reader (untrusted senders, remembering
    /// paused) get none either. Every caller has to say which group it is for.
    pub(crate) fn wrap(
        &self,
        inner: Option<Arc<dyn sovra_core::MemoryReader>>,
        notes: Option<Notes>,
    ) -> Option<Arc<dyn sovra_core::MemoryReader>> {
        let Some(notes) = notes else {
            return inner;
        };
        inner.map(|inner| {
            Arc::new(GroupReader {
                inner,
                knowledge: self.clone(),
                notes,
            }) as Arc<dyn sovra_core::MemoryReader>
        })
    }

    /// Whether this computer is in `group` now.
    pub(crate) async fn is_in(&self, group: GroupId) -> bool {
        match self.group(&group) {
            Some(groups) => groups.group().await == Some(group),
            None => false,
        }
    }

    /// The groups this computer is in now.
    pub(crate) async fn my_groups(&self) -> BTreeSet<GroupId> {
        let all = self.0.read().await;
        (all.values())
            .filter_map(|visible| GroupId::from_hex(&visible.id).ok())
            .collect()
    }

    /// Who has seen all the notes of `group` that ever were on this computer: everyone
    /// in it when none was shared with only a part of it. A note that was taken back
    /// counts too: earlier work can hold its words.
    pub(crate) async fn notes_seen_by(&self, group: GroupId) -> SeenBy {
        let id = group.to_hex();
        let all = self.0.read().await;
        let mut views = (all.values())
            .filter(|visible| visible.id == id)
            .flat_map(|visible| &visible.views)
            .peekable();
        if views.peek().is_none() {
            return SeenBy::Me;
        }
        let is_empty = |view: &KnowledgeView| {
            view.details.is_empty() && view.artifacts.is_empty() && view.unreadable.is_empty()
        };
        views
            .filter(|view| !is_empty(view))
            .fold(SeenBy::Everyone, |all, view| {
                all.and(SeenBy::only(view.space))
            })
    }

    /// The mark of an answer that may be made from `reads`. Where others see what is
    /// written it is what they all see. Anywhere else it names those who have seen all
    /// that came from the group to this computer: its notes, and what others wrote in
    /// its projects. An AI can have put any of it into the work it reads here.
    pub(crate) async fn mark_of(&self, reads: FromGroup, book: Option<&ProjectBook>) -> FromGroup {
        if reads.seen_by != SeenBy::Me {
            return reads;
        }
        let projects = book.map_or(SeenBy::Me, |book| book.others_seen_by(reads.group));
        FromGroup {
            seen_by: self.notes_seen_by(reads.group).await.and(projects),
            ..reads
        }
    }

    /// Whether **Ask this group from my chats** is on.
    pub(crate) async fn asks_its_computers(&self, group: GroupId) -> bool {
        match self.group(&group) {
            Some(groups) => groups.inner.lock().await.record.federated.ask,
            None => false,
        }
    }

    /// The groups, of those `allowed`, whose notes on this computer are clearly about
    /// `question`, best first. It looks only at what is already here: no other
    /// computer is asked, and nothing but the groups' ids comes back.
    pub(crate) async fn clearly_about(
        &self,
        question: &str,
        allowed: impl Fn(GroupId, Space) -> bool,
    ) -> Vec<GroupId> {
        let mut found: Vec<(usize, GroupId)> = {
            let views = self.0.read().await;
            views
                .values()
                .filter_map(|group| {
                    let id = GroupId::from_hex(&group.id).ok()?;
                    let words = (group.views.iter())
                        .filter(|view| allowed(id, view.space))
                        .filter_map(|view| view.clearly_about(question))
                        .max()?;
                    Some((words, id))
                })
                .collect()
        };
        found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        found.into_iter().map(|(_, group)| group).collect()
    }

    /// Searches one group here, and asks its computers when its own switch says so.
    /// What they answer with was ticked for the whole group, and only a question that the
    /// whole group may have is sent to them.
    async fn add_to(&self, context: &mut sovra_core::MemoryContext, question: &str, notes: &Notes) {
        let id = notes.reads.group.to_hex();
        let (details, artifacts) = {
            let views = self.0.read().await;
            let mut hits: Vec<(String, SharedHit)> = Vec::new();
            let mut artifact_hits: Vec<(String, sovra_core::group::SharedArtifactHit)> = Vec::new();
            for g in views.values().filter(|g| g.id == id) {
                for view in g.views.iter().filter(|view| notes.reads.reads(view.space)) {
                    let label = space_group_label(&g.name, view.space, &g.departments);
                    hits.extend(
                        view.search(question, sovra_core::MAX_GROUP_EVIDENCE_ITEMS)
                            .into_iter()
                            .map(|hit| (label.clone(), hit)),
                    );
                    artifact_hits.extend(
                        view.search_artifacts_scored(question, ARTIFACT_EVIDENCE_ITEMS)
                            .into_iter()
                            .map(|hit| (label.clone(), hit)),
                    );
                }
            }
            hits.sort_by(|a, b| b.1.score.total_cmp(&a.1.score));
            artifact_hits.sort_by(|a, b| b.1.score.total_cmp(&a.1.score));
            (
                hits.iter()
                    .map(|(name, hit)| evidence(&hit.detail, Some(&id), Some(name)))
                    .collect::<Vec<_>>(),
                artifact_hits
                    .iter()
                    .take(ARTIFACT_EVIDENCE_ITEMS)
                    .map(|(name, hit)| artifact_evidence(&hit.artifact, Some(&id), Some(name)))
                    .collect::<Vec<_>>(),
            )
        };
        let asked = match self.group(&notes.reads.group) {
            Some(groups) if notes.may_ask(question) => groups.ask_group(question).await,
            Some(_) => {
                if self.asks_its_computers(notes.reads.group).await {
                    notes.was_not_asked(question);
                    let before = context
                        .notice
                        .take()
                        .map_or_else(String::new, |it| it + " ");
                    context.notice = Some(before + NOT_ASKED);
                }
                Vec::new()
            }
            None => Vec::new(),
        };
        // Shared details lead; each other kind keeps a place before the rest fills in.
        let mut details = details.into_iter();
        let mut artifacts = artifacts.into_iter();
        let mut ordered: Vec<sovra_core::GroupEvidence> =
            details.by_ref().take(DETAILS_FIRST).collect();
        ordered.extend(artifacts.next());
        ordered.extend(asked.into_iter().take(ASKED_EVIDENCE_ITEMS));
        ordered.extend(artifacts);
        ordered.extend(details);
        for item in ordered {
            context.push_group(item);
        }
    }
}

/// What the AI is told when the group's computers were not asked.
const NOT_ASKED: &str = "The other computers of the group were not asked: this search can \
hold what only some people there have seen. What they shared with this computer was \
searched. Say so when the answer may be incomplete because of it.";

/// Shared details that come before anything else in group recall.
const DETAILS_FIRST: usize = 3;
/// Most answers from other computers' memories one recall adds.
const ASKED_EVIDENCE_ITEMS: usize = 2;
/// How long recall waits for the group's computers to answer.
const ASK_TIMEOUT: Duration = Duration::from_millis(2_500);
/// A computer that did not answer is not asked again for this long.
const ASK_COOLDOWN_MS: i64 = 5 * 60 * 1_000;

/// Most shared artifacts one recall adds.
const ARTIFACT_EVIDENCE_ITEMS: usize = 2;
/// How much of a shared artifact a helper reads in recall.
const ARTIFACT_EXCERPT_CHARS: usize = 1_200;

/// A shared artifact as recall evidence: its title and opening, attributed.
fn artifact_evidence(
    artifact: &SharedArtifact,
    group_id: Option<&str>,
    group_name: Option<&str>,
) -> sovra_core::GroupEvidence {
    let mut excerpt: String = artifact
        .content
        .chars()
        .take(ARTIFACT_EXCERPT_CHARS)
        .collect();
    if artifact.content.chars().count() > ARTIFACT_EXCERPT_CHARS {
        excerpt.push('…');
    }
    sovra_core::GroupEvidence {
        group_id: group_id.map(str::to_owned),
        group_name: group_name.map(str::to_owned),
        citation: format!("group-artifact:{}", &artifact.id.to_hex()[..12]),
        statement: format!(
            "Shared {} “{}”:\n{excerpt}",
            artifact.kind.label().to_lowercase(),
            artifact.title
        ),
        shared_by: artifact.shared_by.clone(),
        computer: artifact.computer.clone(),
        shared_at: artifact.shared_at,
        valid_at: None,
        disputed: matches!(
            artifact.status,
            sovra_core::group::DetailStatus::Disputed { .. }
        ),
        agreed_by: 0,
    }
}

/// A shared detail as recall evidence, cited by a short stable id.
fn evidence(
    detail: &SharedDetail,
    group_id: Option<&str>,
    group_name: Option<&str>,
) -> sovra_core::GroupEvidence {
    sovra_core::GroupEvidence {
        group_id: group_id.map(str::to_owned),
        group_name: group_name.map(str::to_owned),
        citation: format!("group:{}", &detail.id.to_hex()[..12]),
        statement: detail.text.clone(),
        shared_by: detail.shared_by.clone(),
        computer: detail.computer.clone(),
        shared_at: detail.shared_at,
        valid_at: detail.valid_at,
        disputed: matches!(
            detail.status,
            sovra_core::group::DetailStatus::Disputed { .. }
        ),
        agreed_by: detail.agreed_by.len(),
    }
}

/// Personal recall plus one group's shared details for the same question.
struct GroupReader {
    inner: Arc<dyn sovra_core::MemoryReader>,
    knowledge: GroupKnowledge,
    notes: Notes,
}

#[async_trait::async_trait]
impl sovra_core::MemoryReader for GroupReader {
    async fn search(
        &self,
        query: sovra_core::MemorySearch,
    ) -> Result<sovra_core::MemoryContext, sovra_core::MemoryError> {
        let question = query.text.clone();
        let mut context = self.inner.search(query).await?;
        self.knowledge
            .add_to(&mut context, &question, &self.notes)
            .await;
        Ok(context)
    }

    async fn search_batch(
        &self,
        queries: Vec<sovra_core::MemorySearch>,
    ) -> Result<Vec<sovra_core::MemoryContext>, sovra_core::MemoryError> {
        let questions: Vec<String> = queries.iter().map(|query| query.text.clone()).collect();
        let mut contexts = self.inner.search_batch(queries).await?;
        for (context, question) in contexts.iter_mut().zip(&questions) {
            self.knowledge.add_to(context, question, &self.notes).await;
        }
        Ok(contexts)
    }
}

#[derive(Clone)]
pub(crate) struct GroupRuntime {
    pub(crate) summary: tokio::sync::watch::Receiver<String>,
    now: tokio::sync::watch::Receiver<live_projects::GroupsNow>,
    commands: Sender<GroupCommand>,
    pub(crate) knowledge: GroupKnowledge,
    /// Told once the network of groups is closed; see [`Self::stop`].
    closed: async_channel::Receiver<()>,
    /// Owns every group task; dropping the runtime cancels them all.
    tasks: Arc<std::sync::Mutex<tokio::task::JoinSet<()>>>,
}

/// Why no other computer's AI answers a chat turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoLender {
    /// Borrowing is off in every group.
    SwitchedOff,
    /// It is not clear whose computer this chat may go to.
    NotCertain,
    /// It is on, and not in the group the chat is for.
    NotThisGroup,
    /// It is on in several groups, and the chat is for none of them.
    Several,
    /// The message can hold what not everyone in the group has seen.
    Withheld,
}

/// Who asked for a turn that no other computer's AI answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AskedBy {
    /// The person, in a chat of their own.
    Person,
    /// A task that runs by itself.
    Task,
    /// Somebody who wrote to the person on a linked service.
    SomebodyElse,
}

impl NoLender {
    /// What the person can do about it, when it is about their groups.
    pub(crate) fn hint(self, asked: AskedBy) -> Option<&'static str> {
        match self {
            Self::SwitchedOff => None,
            Self::NotCertain => match asked {
                AskedBy::Person => None,
                AskedBy::Task => Some(
                    "A scheduled task can't borrow an AI from your groups, because it is not certain which group may read it. Connect an AI in Models, and the task can run.",
                ),
                AskedBy::SomebodyElse => Some(
                    "A message from somebody else can't borrow an AI from your groups, because it is not certain which group may read it. Connect an AI in Models, and Sovra can answer it.",
                ),
            },
            Self::NotThisGroup => Some(
                "The group this chat is for does not lend you an AI. Connect an AI in Models, or turn on “Borrow an AI when I don't have one” for that group.",
            ),
            Self::Several => Some(
                "More than one of your groups can lend you an AI. Choose the group this chat is for, above the message box, and ask again.",
            ),
            Self::Withheld => Some(
                "No other computer was asked to answer this, because your message can hold what not everyone in your groups may see. Connect an AI in Models, and Sovra can answer it here.",
            ),
        }
    }
}

/// How long the other computers of a group are given to hear that this one is
/// going, when Sovra closes.
const CLOSING: Duration = Duration::from_secs(1);

fn spawner(
    tasks: &Arc<std::sync::Mutex<tokio::task::JoinSet<()>>>,
    handle: &tokio::runtime::Handle,
) -> Spawn {
    let tasks = Arc::downgrade(tasks);
    let handle = handle.clone();
    Arc::new(move |task| {
        if let Some(tasks) = tasks.upgrade() {
            let mut tasks = tasks.lock().expect("group task set lock is never poisoned");
            // A finished task stays allocated until it is joined, and most work
            // here is short-lived (one task per push, per catch-up, per request):
            // let go of whatever ended since the last spawn.
            while tasks.try_join_next().is_some() {}
            tasks.spawn_on(task, &handle);
        }
    })
}

/// Every group this computer is in. Each has its own worker ([`Groups`]) with its
/// own saved record, people, keys and history; they share one network identity.
/// The host starts them, hands each incoming request to the group it is about,
/// and decides which group the Groups page is showing.
struct Host {
    summary: tokio::sync::watch::Sender<String>,
    /// Told after every change of who is in which group.
    now: tokio::sync::watch::Sender<live_projects::GroupsNow>,
    shared: Shared,
    /// Where the network choices are saved, and what they are now.
    network_file: Option<std::path::PathBuf>,
    network: Mutex<GroupNetworkSettings>,
    /// Where further groups are kept; `None` keeps this computer to one group.
    stores: Option<Arc<dyn sovra_core::group::GroupStores>>,
    next_slot: std::sync::atomic::AtomicU64,
    state: Mutex<HostState>,
}

struct HostState {
    groups: Vec<Arc<Groups>>,
    /// The place ([`Groups::slot`]) of the group on screen.
    shown: u64,
    /// The place kept empty on purpose while its person starts or joins one more
    /// group. Any other place without a group is given up.
    setup: Option<u64>,
}

impl HostState {
    fn at(&self, slot: u64) -> Option<Arc<Groups>> {
        self.groups
            .iter()
            .find(|groups| groups.slot == slot)
            .cloned()
    }
}

impl Host {
    /// Starts a worker for every saved group and shows the first.
    async fn open(self: &Arc<Self>, first: Arc<dyn GroupStore>) {
        *self
            .shared
            .knowledge
            .5
            .write()
            .expect("group host lock is never poisoned") = Some(Arc::downgrade(self));
        let mut stores = vec![first];
        if let Some(more) = &self.stores {
            stores.extend(more.existing().await);
        }
        let mut state = self.state.lock().await;
        for store in stores {
            let groups = self.add(&mut state, store).await;
            if state.groups.len() == 1 {
                state.shown = groups.slot;
            }
            if groups.is_unreadable() {
                self.say(unreadable_group()).await;
            }
        }
        // Show the group its person looked at last, if this computer is in any.
        let mut shown = state.shown;
        let mut latest = None;
        for groups in &state.groups {
            let inner = groups.inner.lock().await;
            if inner.record.group.is_some() && latest.is_none_or(|at| inner.record.shown_at > at) {
                latest = Some(inner.record.shown_at);
                shown = groups.slot;
            }
        }
        self.show(&mut state, shown).await;
        drop(state);
        self.tidy().await;
    }

    /// Starts the worker for one saved (or empty) record and its upkeep.
    async fn add(
        self: &Arc<Self>,
        state: &mut HostState,
        store: Arc<dyn GroupStore>,
    ) -> Arc<Groups> {
        let slot = self
            .next_slot
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let groups = Arc::new(Groups::open(self.shared.clone(), store, slot).await);
        if let Some(id) = groups.group().await {
            self.shared
                .knowledge
                .4
                .write()
                .expect("group registry lock is never poisoned")
                .insert(id, Arc::downgrade(&groups));
        }
        state.groups.push(groups.clone());
        let syncing = groups.clone();
        (self.shared.spawn)(Box::pin(async move {
            // Straight after starting, this computer is not on the internet
            // yet; a first catch-up before then would miss everyone far away
            // and wait a whole round to try again.
            syncing
                .transport
                .wait_until_reachable(STARTUP_REACH_WAIT_MS)
                .await;
            while !syncing.retired.load(std::sync::atomic::Ordering::SeqCst) {
                syncing.sync_all().await;
                tokio::select! {
                    () = tokio::time::sleep(SYNC_EVERY) => {}
                    () = syncing.resync.notified() => {}
                }
            }
        }));
        let watching = groups.clone();
        (self.shared.spawn)(Box::pin(async move {
            // Losing or regaining the internet shows on the screen within
            // seconds, and coming back online catches up at once instead of
            // at the next round.
            let mut last = watching.transport.reachability();
            while !watching.retired.load(std::sync::atomic::Ordering::SeqCst) {
                tokio::time::sleep(REACH_WATCH_EVERY).await;
                let reach = watching.transport.reachability();
                if reach == last {
                    continue;
                }
                last = reach;
                if reach == sovra_core::group::Reachability::Anywhere {
                    watching.sync_all().await;
                } else {
                    watching.publish_network(false).await;
                }
            }
        }));
        groups
    }

    /// Puts the group in place `slot` on the screen and says everything about it.
    async fn show(&self, state: &mut HostState, slot: u64) {
        state.shown = slot;
        for groups in &state.groups {
            groups
                .shown
                .store(groups.slot == slot, std::sync::atomic::Ordering::SeqCst);
        }
        self.memberships(state).await;
        if let Some(groups) = state.at(slot) {
            // Remembered across restarts: the app opens on this group again.
            {
                let mut inner = groups.inner.lock().await;
                if inner.record.group.is_some() {
                    inner.record.shown_at = Some(now());
                    groups.persist(&inner).await;
                }
            }
            groups.publish_loaded().await;
            groups.publish_presence().await;
        }
    }

    /// Returns true if any worker on this computer is currently in `group`.
    async fn has_group(&self, group: &GroupId) -> bool {
        let groups = self.state.lock().await.groups.clone();
        for entry in groups {
            if entry.group().await == Some(*group) {
                return true;
            }
        }
        false
    }

    /// Computes enriched [`GroupSummary`] rows across all memberships.
    async fn summaries(&self, state: &HostState) -> Vec<sovra_core::group::GroupSummary> {
        let me = self.shared.transport.this_device();
        let current = now();
        let mut list = Vec::new();
        for groups in &state.groups {
            let inner = groups.inner.lock().await;
            let Some(roster) = &inner.roster else {
                continue;
            };
            let now_holds: usize = std::iter::once(&inner.view)
                .chain(inner.pairs.values())
                .map(|view| {
                    let (details, artifacts) = view.shared_counts();
                    details + artifacts
                })
                .sum();
            let seen = &groups.seen;
            let order = std::sync::atomic::Ordering::SeqCst;
            if groups.slot == state.shown || seen.load(order) == usize::MAX {
                seen.store(now_holds, order);
            }
            let new = now_holds.saturating_sub(seen.load(order));
            let my_member = roster.owner_of(&me);
            let role = my_member.map_or(sovra_core::group::Role::Viewer, |m| m.role);
            let can_share = role.writes();
            let can_borrow_ai = inner.record.work.use_group;
            let my_person = my_member.map(|m| m.person);
            let total_peers = roster
                .people
                .values()
                .flat_map(|member| member.devices.keys())
                .filter(|device| **device != me)
                .count();
            let online_peers = roster
                .people
                .values()
                .flat_map(|member| member.devices.keys())
                .filter(|device| **device != me)
                .filter(|device| {
                    inner.last_seen.get(*device).is_some_and(|at| {
                        current.millis().saturating_sub(at.millis())
                            < sovra_core::group::ONLINE_WINDOW_MS
                    })
                })
                .count();
            let circles = my_person
                .map(|person| {
                    roster
                        .departments
                        .iter()
                        .filter(|(_, dept)| dept.members.contains(&person))
                        .map(|(id, dept)| (*id, dept.name.clone()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let mut others: Vec<(PersonId, String)> = roster
                .people
                .iter()
                .filter(|(id, _)| Some(**id) != my_person)
                .map(|(id, member)| (*id, member.name.clone()))
                .collect();
            others.sort_by_key(|a| a.1.to_lowercase());
            list.push(sovra_core::group::GroupSummary {
                group: roster.group,
                name: roster.name.clone(),
                people: roster.people.len(),
                you: my_member
                    .map(|member| member.name.clone())
                    .unwrap_or_default(),
                shown: groups.slot == state.shown,
                new,
                role,
                can_share,
                can_borrow_ai,
                online_peers,
                total_peers,
                circles,
                others,
            });
        }
        list
    }

    /// Tells the screen which groups this computer is in.
    async fn memberships(&self, state: &HostState) {
        let me = self.shared.transport.this_device();
        let list = self.summaries(state).await;
        let mut projects = Vec::new();
        for groups in &state.groups {
            let inner = groups.inner.lock().await;
            let Some(roster) = &inner.roster else {
                continue;
            };
            if let Some(audience) = ProjectAudience::of(roster, &me) {
                projects.push(ProjectGroup {
                    audience,
                    me,
                    projects: std::iter::once(&inner.view)
                        .chain(inner.pairs.values())
                        .flat_map(|view| view.artifacts.values())
                        .filter(|item| item.language == SHARED_PROJECT)
                        .cloned()
                        .collect(),
                });
            }
        }
        self.summary
            .send_replace(if state.groups.iter().any(|group| group.is_unreadable()) {
                "Some groups could not be read. Open Groups on your computer to try again.".into()
            } else {
                sovra_core::group::group_summary(list.iter().map(|g| g.name.as_str()))
            });
        let _ = self
            .shared
            .events
            .send(Event::Group(Box::new(GroupEvent::Memberships(list))))
            .await;
        let _ = self
            .shared
            .events
            .send(Event::Group(Box::new(GroupEvent::ProjectGroups(projects))))
            .await;
    }

    /// Gives up places that no longer hold a group (this computer left it or was
    /// removed), keeps the screen on a group that exists, and refreshes the list.
    async fn tidy(&self) {
        let mut state = self.state.lock().await;
        let mut held = Vec::new();
        for groups in &state.groups {
            held.push((groups.slot, groups.group().await.is_some()));
        }
        let holds = |slot: u64| held.iter().any(|(at, group)| *at == slot && *group);
        // The place set aside for one more group has its group now.
        if state.setup.is_some_and(holds) {
            state.setup = None;
        }
        let first_group = held.iter().find(|(_, group)| *group).map(|(slot, _)| *slot);
        // An empty place on screen with no group anywhere is where the first
        // group gets started; with groups elsewhere, show one of those.
        if !holds(state.shown) && state.setup != Some(state.shown) {
            match first_group {
                Some(slot) => self.show(&mut state, slot).await,
                None => state.setup = Some(state.shown),
            }
        }
        let keep = (state.shown, state.setup);
        let gone: Vec<Arc<Groups>> = state
            .groups
            .iter()
            .filter(|groups| {
                // A record that could not be read is not a group this computer
                // left: its file stays exactly as it is.
                !groups.is_unreadable()
                    && !holds(groups.slot)
                    && groups.slot != keep.0
                    && Some(groups.slot) != keep.1
            })
            .cloned()
            .collect();
        for groups in gone {
            groups
                .retired
                .store(true, std::sync::atomic::Ordering::SeqCst);
            self.shared.knowledge.0.write().await.remove(&groups.slot);
            self.shared
                .knowledge
                .4
                .write()
                .expect("group registry lock is never poisoned")
                .retain(|_, weak| {
                    weak.upgrade()
                        .is_some_and(|existing| !Arc::ptr_eq(&existing, &groups))
                });
            if let Err(error) = groups.store.remove().await {
                tracing::warn!(%error, "a left group's record could not be removed");
            }
            state.groups.retain(|kept| kept.slot != groups.slot);
        }
        self.memberships(&state).await;
        drop(state);
        self.now.send_modify(live_projects::GroupsNow::changed);
    }

    /// The empty place for starting or joining one more group, made if needed.
    async fn setup_place(self: &Arc<Self>, state: &mut HostState) -> Option<u64> {
        for groups in &state.groups {
            // Never start a new group on top of a saved one that could not be read.
            if groups.group().await.is_none() && !groups.is_unreadable() {
                state.setup = Some(groups.slot);
                return Some(groups.slot);
            }
        }
        let store = self.stores.as_ref()?.fresh()?;
        let groups = self.add(state, store).await;
        state.setup = Some(groups.slot);
        Some(groups.slot)
    }

    async fn say(&self, problem: GroupProblem) {
        let _ = self
            .shared
            .events
            .send(Event::Group(Box::new(GroupEvent::Problem(problem))))
            .await;
    }

    async fn command(self: &Arc<Self>, command: GroupCommand) {
        let mut state = self.state.lock().await;
        match command {
            GroupCommand::Project(publication) => {
                let group = publication.audience.id;
                let mut target = None;
                for groups in &state.groups {
                    if groups.group().await == Some(group) {
                        target = Some(groups.clone());
                        break;
                    }
                }
                drop(state);
                let result = match target {
                    Some(groups) if !groups.is_unreadable() => {
                        groups.publish_project(&publication).await
                    }
                    Some(_) => Err(unreadable_group()),
                    None => Err(not_in_that_group()),
                };
                self.tidy().await;
                let _ = self
                    .shared
                    .events
                    .send(Event::Group(Box::new(GroupEvent::ProjectResult {
                        group,
                        id: publication.id,
                        result,
                    })))
                    .await;
            }
            GroupCommand::Switch { group } => {
                let mut found = None;
                for groups in &state.groups {
                    if groups.group().await == Some(group) {
                        found = Some(groups.slot);
                    }
                }
                if let Some(slot) = found {
                    // Leaving the start-or-join page gives its place up.
                    state.setup = None;
                    self.show(&mut state, slot).await;
                    drop(state);
                    self.tidy().await;
                } else {
                    drop(state);
                    self.say(not_in_that_group()).await;
                }
            }
            GroupCommand::StartAnother => {
                if let Some(slot) = self.setup_place(&mut state).await {
                    self.show(&mut state, slot).await;
                } else {
                    drop(state);
                    self.say(one_group_only()).await;
                }
            }
            GroupCommand::SetRelay { relay } => {
                drop(state);
                self.set_relay(&relay).await;
            }
            GroupCommand::Load => {
                let shown = state.at(state.shown);
                // Opening Groups also reads again any saved group that could
                // not be read at start, wherever it is; the one on screen
                // retries itself below.
                let unread: Vec<Arc<Groups>> = state
                    .groups
                    .iter()
                    .filter(|groups| groups.is_unreadable() && groups.slot != state.shown)
                    .cloned()
                    .collect();
                drop(state);
                for groups in unread {
                    if groups.retry_load().await {
                        let _ = self.shared.changed.try_send(());
                    } else {
                        self.say(unreadable_group()).await;
                    }
                }
                self.tell_relay().await;
                if let Some(groups) = shown {
                    groups.command(GroupCommand::Load).await;
                }
            }
            GroupCommand::In { group, command } => {
                let mut found = None;
                for groups in &state.groups {
                    if groups.group().await == Some(group) {
                        found = Some(groups.clone());
                    }
                }
                drop(state);
                match found {
                    Some(groups) => groups.command(*command).await,
                    None => self.say(not_in_that_group()).await,
                }
            }
            command @ (GroupCommand::Create { .. }
            | GroupCommand::Join { .. }
            | GroupCommand::JoinWithCode { .. }) => {
                // A link to a group this computer is already in would only be
                // refused by the other side, after spending its one use.
                if let GroupCommand::Join { link, .. } = &command
                    && let Ok(link) = JoinLink::parse(link, now())
                {
                    for groups in &state.groups {
                        if groups.group().await == Some(link.group) {
                            drop(state);
                            self.say(GroupProblem::Other(
                                "This computer is already in that group.".into(),
                            ))
                            .await;
                            return;
                        }
                    }
                }
                // Starting or joining while a group is on screen means one more
                // group: it gets a place of its own.
                let shown = state.at(state.shown);
                let needs_place = match &shown {
                    // A place whose saved record could not be read is not empty.
                    Some(groups) => groups.group().await.is_some() || groups.is_unreadable(),
                    None => true,
                };
                let target = if needs_place {
                    if let Some(slot) = self.setup_place(&mut state).await {
                        self.show(&mut state, slot).await;
                        state.at(slot)
                    } else {
                        drop(state);
                        self.say(one_group_only()).await;
                        return;
                    }
                } else {
                    shown
                };
                drop(state);
                if let Some(groups) = target {
                    groups.command(command).await;
                }
            }
            command => {
                // With more than one group, the one on screen says nothing about which
                // one this is for.
                if command.needs_a_group() {
                    let mut joined = 0;
                    for groups in &state.groups {
                        joined +=
                            usize::from(groups.group().await.is_some() || groups.is_unreadable());
                    }
                    if joined > 1 {
                        drop(state);
                        self.say(which_group()).await;
                        return;
                    }
                }
                let shown = state.at(state.shown);
                drop(state);
                if let Some(groups) = shown {
                    groups.command(command).await;
                }
            }
        }
    }

    async fn tell_relay(&self) {
        let relay = self.network.lock().await.relay.clone();
        let _ = self
            .shared
            .events
            .send(Event::Group(Box::new(GroupEvent::Relay(relay))))
            .await;
    }

    /// "Use my own relay": checks the address, keeps it, and moves this computer
    /// onto it straight away. An empty address goes back to the standard relays.
    async fn set_relay(&self, typed: &str) {
        let relay = match check_relay(typed) {
            Ok(relay) => relay,
            Err(problem) => {
                self.say(GroupProblem::Other(problem.to_string())).await;
                return;
            }
        };
        let settings = GroupNetworkSettings {
            relay: relay.clone(),
        };
        if let Some(file) = &self.network_file
            && let Err(error) = save_network(file, &settings).await
        {
            tracing::warn!(%error, "group network choice not saved");
            self.say(GroupProblem::Other(format!(
                "This computer couldn't keep that choice: {error}. Nothing was changed. Try again."
            )))
            .await;
            return;
        }
        *self.network.lock().await = settings;
        if let Err(error) = self.shared.transport.use_relay(relay).await {
            tracing::warn!(%error, "relay choice not applied until restart");
            self.say(GroupProblem::Other(
                "Saved. Sovra switches to it the next time it starts.".into(),
            ))
            .await;
        }
        self.tell_relay().await;
    }

    /// The group an incoming request is about.
    async fn about(&self, request: &PeerRequest) -> Option<Arc<Groups>> {
        let state = self.state.lock().await;
        let group = match request {
            // A same-room code names no group (or optional group for CPace): it
            // belongs to whichever group holds the active pairing slot.
            PeerRequest::JoinByCode { .. }
            | PeerRequest::ConfirmJoin { .. }
            | PeerRequest::PakeStart { .. }
            | PeerRequest::PakeConfirm { .. } => {
                if let PeerRequest::PakeStart {
                    group: Some(group), ..
                } = request
                {
                    for groups in &state.groups {
                        if groups.group().await == Some(*group) {
                            return Some(groups.clone());
                        }
                    }
                }
                let active_slot = *self
                    .shared
                    .active_pairing
                    .lock()
                    .expect("active pairing lock");
                if let Some(slot) = active_slot
                    && let Some(groups) = state.at(slot)
                {
                    return Some(groups);
                }
                for groups in &state.groups {
                    let inner = groups.inner.lock().await;
                    if inner.short.is_some()
                        || inner.pending_pair.is_some()
                        || inner.pending_pake.is_some()
                    {
                        return Some(groups.clone());
                    }
                }
                return state.at(state.shown);
            }
            PeerRequest::Join { group, .. }
            | PeerRequest::Sync { group, .. }
            | PeerRequest::SyncCheck { group, .. }
            | PeerRequest::Push { group, .. }
            | PeerRequest::Ask { group, .. }
            | PeerRequest::Work { group, .. }
            | PeerRequest::WorkNext { group, .. }
            | PeerRequest::WorkCancel { group, .. }
            | PeerRequest::AuditSync { group, .. }
            | PeerRequest::Training { group, .. }
            | PeerRequest::Invites { group, .. }
            | PeerRequest::GetBlobChunk { group, .. }
            | PeerRequest::HeadDigest { group, .. } => *group,
        };
        for groups in &state.groups {
            if groups.group().await == Some(group) {
                return Some(groups.clone());
            }
        }
        None
    }
}

fn not_in_that_group() -> GroupProblem {
    GroupProblem::Other("This computer isn't in that group any more.".into())
}

fn which_group() -> GroupProblem {
    GroupProblem::Other(
        "This computer is in more than one group, so nothing was done. Choose the group and try again."
            .into(),
    )
}

/// Nobody can tell who something is for when what it is about is not here.
fn not_shared_here() -> GroupProblem {
    GroupProblem::Other(
        "That is no longer shared with the same people, so nothing was sent or changed.".into(),
    )
}

fn one_group_only() -> GroupProblem {
    GroupProblem::Other("This computer can only be in one group. Leave it first.".into())
}

/// Hands each request from another computer to the group it is about.
struct Router(Arc<Host>);

#[async_trait::async_trait]
impl PeerHandler for Router {
    async fn handle(&self, from: DeviceId, request: PeerRequest) -> PeerResponse {
        match self.0.about(&request).await {
            Some(groups) => GroupHandler(groups).handle(from, request).await,
            None => PeerResponse::Refused {
                reason: Refusal::WrongGroup,
            },
        }
    }

    /// A computer in the roster of any group here. Uses the lock-free-style
    /// `RwLock<BTreeSet<DeviceId>>` cache updated by `refold` so incoming streams
    /// never walk every group's async mutex.
    async fn knows(&self, from: DeviceId) -> bool {
        self.0.shared.knowledge.knows(&from)
    }
}

impl GroupRuntime {
    pub(crate) fn start(
        services: Option<GroupServices>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (commands, receiver) = async_channel::bounded::<GroupCommand>(32);
        let (summary_tx, summary) = tokio::sync::watch::channel(
            "Checking this computer’s Sovra groups… Try again in a moment.".to_owned(),
        );
        let (now_tx, now_rx) = tokio::sync::watch::channel(live_projects::GroupsNow::Starting);
        let knowledge = GroupKnowledge::default();
        if let Some(model) = services
            .as_ref()
            .and_then(|services| services.helper_model.clone())
        {
            let open: LocalModel = Arc::new(move || {
                let model = model.clone();
                Box::pin(async move { Some(model) })
            });
            *knowledge
                .2
                .write()
                .expect("local model lock is never poisoned") = Some(open);
        }
        let tasks = Arc::new(std::sync::Mutex::new(tokio::task::JoinSet::new()));
        let spawn = spawner(&tasks, handle);
        let readers = knowledge.clone();
        let launch = spawn.clone();
        let (closing, closed) = async_channel::bounded::<()>(1);
        launch(Box::pin(async move {
            // Dropped when this task is over, which is what `stop` waits for.
            let _closing = closing;
            let unavailable_summary = "I couldn’t check this computer’s groups. Open Groups on the computer to try again.";
            let Some(services) = services else {
                summary_tx.send_replace(unavailable_summary.into());
                now_tx.send_replace(live_projects::GroupsNow::Unavailable);
                while let Ok(command) = receiver.recv().await {
                    if matches!(command, GroupCommand::Load) {
                        // Say so instead of leaving "Getting your group ready…".
                        unavailable_now(&events, unavailable()).await;
                    } else {
                        problem(&events, command, unavailable()).await;
                    }
                }
                return;
            };
            let network = match &services.network {
                Some(file) => load_network(file).await,
                None => GroupNetworkSettings::default(),
            };
            // Each failure says why on the Groups page; each Load (its Try
            // again button) tries once more, so fixing the cause is enough.
            // Set once a Load (Try again) was taken to retry: it is answered
            // as soon as Groups have started.
            let mut asked = false;
            let transport = loop {
                match (services.transport)(network.relay.clone()).await {
                    Ok(transport) => break transport,
                    Err(why) => {
                        summary_tx.send_replace(unavailable_summary.into());
                        now_tx.send_replace(live_projects::GroupsNow::Unavailable);
                        tracing::warn!(problem = why.message(), "groups could not start");
                        // Loads that queued while starting were answered by this try;
                        // anything else is told why it can't be done.
                        while let Ok(command) = receiver.try_recv() {
                            if !matches!(command, GroupCommand::Load) {
                                problem(&events, command, why.clone()).await;
                            }
                        }
                        unavailable_now(&events, why.clone()).await;
                        loop {
                            let Ok(command) = receiver.recv().await else {
                                return;
                            };
                            if matches!(command, GroupCommand::Load) {
                                asked = true;
                                break;
                            }
                            problem(&events, command, why.clone()).await;
                        }
                    }
                }
            };
            let (changed, changes) = async_channel::bounded::<()>(1);
            let blobs = BlobStore::from_dir(services.blobs_dir);
            let active_pairing = Arc::new(std::sync::Mutex::new(None));
            let uploads = Arc::new(Mutex::new(std::collections::BTreeMap::new()));
            let host = Arc::new(Host {
                summary: summary_tx,
                now: now_tx,
                network_file: services.network.clone(),
                network: Mutex::new(network),
                shared: Shared {
                    transport,
                    qr: services.qr,
                    events,
                    knowledge: readers.clone(),
                    spawn: spawn.clone(),
                    changed,
                    blobs,
                    downloads: services.downloads.map(Arc::from),
                    active_pairing,
                    uploads,
                },
                stores: services.more,
                next_slot: std::sync::atomic::AtomicU64::new(0),
                state: Mutex::new(HostState {
                    groups: Vec::new(),
                    shown: 0,
                    setup: None,
                }),
            });
            // Start serving before opening groups so pooled outbound connections
            // always have a bidirectional request handler ready.
            let serving = host.clone();
            spawn(Box::pin(async move {
                let handler: Arc<dyn PeerHandler> = Arc::new(Router(serving.clone()));
                // Packing and unpacking a message of several megabytes takes a
                // noticeable fraction of a second: off the async threads.
                serving.shared.transport.offload_with(Arc::new(|work| {
                    Box::pin(async move {
                        let _ = tokio::task::spawn_blocking(work).await;
                    })
                }));
                serving
                    .shared
                    .transport
                    .serve(handler, serving.shared.spawn.clone())
                    .await;
            }));
            host.open(services.store).await;
            if asked {
                host.command(GroupCommand::Load).await;
            }
            let tidying = host.clone();
            spawn(Box::pin(async move {
                while changes.recv().await.is_ok() {
                    tidying.tidy().await;
                }
            }));
            while let Ok(command) = receiver.recv().await {
                host.command(command).await;
            }
            host.shared.transport.close().await;
        }));
        Self {
            summary,
            now: now_rx,
            commands,
            knowledge,
            closed,
            tasks,
        }
    }

    /// Closes the network of groups, then ends every task of theirs. Dropped
    /// without this, the network is never closed: its own tasks go on, and
    /// Sovra waits for them until it gives up.
    pub(crate) async fn stop(self) {
        self.commands.close();
        if tokio::time::timeout(CLOSING, self.closed.recv())
            .await
            .is_err()
        {
            tracing::debug!("the network of groups did not close in time");
        }
    }

    /// Lets group members hand chat work to this computer's selected AI (when the
    /// owner allows), unless the composition root gave a fixed helper AI.
    pub(crate) fn attach_model_unless_given(&self, open: LocalModel) {
        let mut slot = self
            .knowledge
            .2
            .write()
            .expect("local model lock is never poisoned");
        if slot.is_none() {
            *slot = Some(open);
        }
    }

    /// A way to hand a chat turn to a free computer, when this computer's owner turned
    /// that on. A chat for a group goes to that group's computers only. One that is
    /// Just me goes to the one group it was turned on for; with several nobody can say
    /// which was meant, so it goes to none. Where borrowing is off in every group, groups
    /// have nothing to do with it, and the answer does not speak of them.
    pub(crate) async fn work_peer(
        &self,
        lender: Lender,
    ) -> Result<Arc<dyn sovra_core::group::WorkPeer>, NoLender> {
        let mut lenders = Vec::new();
        for (id, groups) in self.knowledge.all_groups() {
            let inner = groups.inner.lock().await;
            let lends = inner.record.work.use_group && inner.roster.is_some();
            drop(inner);
            if lends {
                lenders.push((id, groups));
            }
        }
        if lenders.is_empty() {
            return Err(NoLender::SwitchedOff);
        }
        match lender {
            Lender::Nobody => return Err(NoLender::NotCertain),
            Lender::Withheld => return Err(NoLender::Withheld),
            Lender::Group(group) => lenders.retain(|(id, _)| *id == group),
            Lender::OnlyOne => {}
        }
        match lenders.len() {
            0 => Err(NoLender::NotThisGroup),
            1 => {
                let (_, groups) = lenders.remove(0);
                Ok(Arc::new(GroupWork(groups)) as Arc<dyn sovra_core::group::WorkPeer>)
            }
            _ => Err(NoLender::Several),
        }
    }

    /// Lets other computers' helpers ask about details ticked for their group (when
    /// the owner allows). A correction, removal or pause made meanwhile is told to the
    /// screen, so the number of details it shows is the number that would be used.
    pub(crate) fn attach_memory(&self, memory: AnswerMemory, handle: &tokio::runtime::Handle) {
        let mut changes = memory.changes();
        *self
            .knowledge
            .1
            .write()
            .expect("local memory lock is never poisoned") = Some(memory);
        let knowledge = self.knowledge.clone();
        spawner(&self.tasks, handle)(Box::pin(async move {
            while changes.next().await {
                for (_, groups) in knowledge.all_groups() {
                    groups.publish_answer_ready().await;
                }
            }
        }));
    }

    pub(crate) fn send(&self, command: GroupCommand) -> Result<(), Box<GroupEvent>> {
        self.commands.try_send(command).map_err(|error| {
            failed_command(
                error.into_inner(),
                GroupProblem::Other(
                    "Groups is busy or stopped. Your request wasn't sent. Please try again.".into(),
                ),
            )
        })
    }
}

/// How long the helper holds a `WorkNext` waiting for new words.
const WORK_POLL: Duration = Duration::from_secs(1);
/// Finished jobs are forgotten this long after they started.
const JOB_KEEP_MS: i64 = 10 * 60 * 1_000;

/// One chat job running on this computer for someone else.
#[derive(Clone)]
struct RunningJob {
    owner: DeviceId,
    started: Timestamp,
    buffer: Arc<std::sync::Mutex<sovra_core::group::JobBuffer>>,
    cancelled: Arc<std::sync::atomic::AtomicBool>,
    changed: Arc<tokio::sync::Notify>,
}

impl RunningJob {
    fn new(owner: DeviceId) -> Self {
        Self {
            owner,
            started: now(),
            buffer: Arc::default(),
            cancelled: Arc::default(),
            changed: Arc::new(tokio::sync::Notify::new()),
        }
    }

    fn push(&self, text: &str) {
        self.buffer
            .lock()
            .expect("job buffer lock is never poisoned")
            .text
            .push_str(text);
        self.changed.notify_waiters();
    }

    fn finish(&self, failed: Option<String>) {
        {
            let mut buffer = self
                .buffer
                .lock()
                .expect("job buffer lock is never poisoned");
            buffer.done = true;
            buffer.failed = failed;
        }
        self.changed.notify_waiters();
    }

    fn progress(&self, from: usize) -> sovra_core::group::WorkProgress {
        self.buffer
            .lock()
            .expect("job buffer lock is never poisoned")
            .since(from)
    }

    fn has_words(&self) -> bool {
        !self
            .buffer
            .lock()
            .expect("job buffer lock is never poisoned")
            .text
            .trim()
            .is_empty()
    }

    fn finished(&self) -> bool {
        self.buffer
            .lock()
            .expect("job buffer lock is never poisoned")
            .done
    }
}

/// Result of asking a peer whether it holds the same membership and knowledge digests.
enum HoldsSame {
    Same,
    Different,
    Unreachable,
    Fallback,
}

/// Rank a candidate socket address for `build_join_link`, preferring RFC1918 LAN IPv4
/// over virtual bridge/VPN/CGNAT/link-local/loopback/IPv6 addresses.
fn addr_priority(text: &str) -> u8 {
    let ip = text
        .parse::<std::net::SocketAddr>()
        .map(|sock| sock.ip())
        .or_else(|_| text.parse::<std::net::IpAddr>());
    let Ok(ip) = ip else {
        return 6;
    };
    match ip {
        std::net::IpAddr::V4(v4) => {
            let octets = v4.octets();
            if v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() {
                5
            } else if octets[0] == 192 && octets[1] == 168 {
                0
            } else if octets[0] == 10 {
                1
            } else if octets[0] == 172 && (16..=31).contains(&octets[1]) {
                // Likely Docker/Podman/virtual bridge; keep below 192.168/10.
                3
            } else if octets[0] == 100 && (64..=127).contains(&octets[1]) {
                // CGNAT / Tailscale-style overlay.
                3
            } else {
                2
            }
        }
        std::net::IpAddr::V6(v6) => {
            if v6.is_loopback() || v6.is_unspecified() || (v6.segments()[0] & 0xffc0) == 0xfe80 {
                5
            } else {
                4
            }
        }
    }
}

/// How long a helping computer may take to answer one chat job.
const JOB_TIMEOUT: Duration = Duration::from_secs(120);
/// Cooldown after a peer answers `Refusal::NotHelping` before asking it again.
const WORK_NOT_HELPING_COOLDOWN_MS: i64 = 60 * 1_000;
/// Cooldown after a peer fails to respond to a work request.
const WORK_UNREACHABLE_COOLDOWN_MS: i64 = 30 * 1_000;
/// Initial exponential backoff after a peer fails to answer a sync round.
const SYNC_BACKOFF_BASE_MS: i64 = 5 * 1_000;
/// Maximum exponential backoff for an unreachable peer during background sync.
const SYNC_BACKOFF_MAX_MS: i64 = 60 * 1_000;
/// Consecutive TLS authentication failures before pruning stale cached IP addresses.
const AUTH_FAILURE_PRUNE_THRESHOLD: u32 = 3;

/// Asking side of work handoff: tries the group's other computers, most recently
/// heard from first, until one answers.
struct GroupWork(Arc<Groups>);

#[async_trait::async_trait]
impl sovra_core::group::WorkPeer for GroupWork {
    async fn start(
        &self,
        job: sovra_core::group::ChatJob,
        avoid: &[DeviceId],
    ) -> Result<sovra_core::group::WorkTicket, sovra_core::group::WorkError> {
        sovra_core::group::check_job(&job)?;
        let groups = &self.0;
        let (group, candidates, fallback_candidates) = {
            let mut inner = groups.inner.lock().await;
            let Some(roster) = inner.roster.clone() else {
                return Err(sovra_core::group::WorkError::NobodyFree);
            };
            let at = now();
            inner.work_cooldown.retain(|_, until| *until > at);
            let order = sovra_core::group::helper_order(
                groups
                    .peers(&inner)
                    .into_iter()
                    .map(|peer| peer.device)
                    .filter(|device| !avoid.contains(device)),
                &inner.last_seen,
                &groups.me(),
            );
            let to_entry = |device: DeviceId| {
                let member = roster.owner_of(&device);
                (
                    Groups::address_of(&inner.record, device),
                    member.map(|m| m.name.clone()).unwrap_or_default(),
                    member
                        .and_then(|m| m.devices.get(&device))
                        .map(|entry| entry.name.clone())
                        .unwrap_or_default(),
                )
            };
            let mut active = Vec::new();
            let mut cooling = Vec::new();
            for device in order {
                if inner
                    .work_cooldown
                    .get(&device)
                    .is_some_and(|until| *until > at)
                {
                    cooling.push(to_entry(device));
                } else {
                    active.push(to_entry(device));
                }
            }
            (roster.group, active, cooling)
        };
        let to_try = if candidates.is_empty() {
            // If every peer is cooling down (e.g. a 2-computer group where the
            // helper just turned helping on), fall back to trying them so the
            // person isn't blocked for the whole cooldown window.
            fallback_candidates
        } else {
            candidates
        };
        for (peer, helper_name, computer) in to_try {
            let Some(id) = random::<16>().map(sovra_core::group::JobId) else {
                return Err(sovra_core::group::WorkError::Failed(
                    "this computer couldn't make a job id".into(),
                ));
            };
            let request = PeerRequest::Work {
                group,
                id,
                job: job.clone(),
            };
            match groups.ask(&peer, request).await {
                Ok(PeerResponse::WorkStarted) => {
                    groups.inner.lock().await.work_cooldown.remove(&peer.device);
                    return Ok(sovra_core::group::WorkTicket {
                        id,
                        helper: peer.device,
                        helper_name,
                        computer,
                    });
                }
                Ok(PeerResponse::Refused {
                    reason: Refusal::NotHelping,
                }) => {
                    groups.inner.lock().await.work_cooldown.insert(
                        peer.device,
                        Timestamp(now().0.saturating_add(WORK_NOT_HELPING_COOLDOWN_MS)),
                    );
                }
                Err(_) => {
                    groups.inner.lock().await.work_cooldown.insert(
                        peer.device,
                        Timestamp(now().0.saturating_add(WORK_UNREACHABLE_COOLDOWN_MS)),
                    );
                }
                Ok(_) => {}
            }
        }
        Err(sovra_core::group::WorkError::NobodyFree)
    }

    async fn next(
        &self,
        ticket: &sovra_core::group::WorkTicket,
        from: usize,
    ) -> Result<sovra_core::group::WorkProgress, sovra_core::group::WorkError> {
        let groups = &self.0;
        let (group, peer) = {
            let inner = groups.inner.lock().await;
            let Some(group) = inner.record.group else {
                return Err(sovra_core::group::WorkError::NobodyFree);
            };
            (group, Groups::address_of(&inner.record, ticket.helper))
        };
        let request = PeerRequest::WorkNext {
            group,
            id: ticket.id,
            from,
        };
        match groups.ask(&peer, request).await {
            Ok(PeerResponse::WorkProgress { progress }) => Ok(progress),
            Ok(other) => Err(sovra_core::group::WorkError::Failed(format!("{other:?}"))),
            Err(error) => Err(sovra_core::group::WorkError::Failed(error)),
        }
    }

    fn cancel(&self, ticket: &sovra_core::group::WorkTicket) {
        let groups = self.0.clone();
        let ticket = ticket.clone();
        (self.0.spawn)(Box::pin(async move {
            let (group, peer) = {
                let inner = groups.inner.lock().await;
                let Some(group) = inner.record.group else {
                    return;
                };
                (group, Groups::address_of(&inner.record, ticket.helper))
            };
            let request = PeerRequest::WorkCancel {
                group,
                id: ticket.id,
            };
            if let Err(error) = groups.ask(&peer, request).await {
                tracing::debug!(%error, "job cancel not delivered");
            }
        }));
    }
}

/// A receiver for the inviting person's picture answer, if a join is pending.
fn pending_answer(
    pending: Option<&PendingPair>,
) -> Option<tokio::sync::watch::Receiver<Option<bool>>> {
    pending.map(|pending| pending.answer.subscribe())
}

/// Said when a saved group's file exists but could not be read. The file is
/// left alone: it may open fine with another version of the app, or once the
/// disk answers again.
fn unreadable_group() -> GroupProblem {
    GroupProblem::Other(
        "This group's saved file couldn't be read. Nothing was changed. Open Groups again to \
         retry, or restart Sovra."
            .into(),
    )
}

fn unavailable() -> GroupProblem {
    GroupProblem::Other("Groups aren't available in this session.".into())
}

async fn unavailable_now(events: &Sender<Event>, problem: GroupProblem) {
    let _ = events
        .send(Event::Group(Box::new(GroupEvent::Unavailable(problem))))
        .await;
}

/// The saved network choices; none saved (or unreadable) means the standard relays.
async fn load_network(file: &std::path::Path) -> GroupNetworkSettings {
    match tokio::fs::read(file).await {
        Ok(bytes) => serde_json::from_slice::<GroupNetworkSettings>(&bytes)
            .ok()
            // Re-checked: a hand-edited file never reaches the network unchecked.
            .and_then(|saved| {
                let relay = check_relay(saved.relay.as_deref().unwrap_or_default()).ok()?;
                Some(GroupNetworkSettings { relay })
            })
            .unwrap_or_else(|| {
                tracing::warn!(file = %file.display(), "group network choices unreadable; using the standard relays");
                GroupNetworkSettings::default()
            }),
        Err(_) => GroupNetworkSettings::default(),
    }
}

/// Saves the network choices whole, through a temporary file, so a crash never
/// leaves half of one.
async fn save_network(
    file: &std::path::Path,
    settings: &GroupNetworkSettings,
) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(settings).map_err(|error| error.to_string())?;
    if let Some(dir) = file.parent() {
        tokio::fs::create_dir_all(dir)
            .await
            .map_err(|error| error.to_string())?;
    }
    let temporary = file.with_extension("json.tmp");
    tokio::fs::write(&temporary, bytes)
        .await
        .map_err(|error| error.to_string())?;
    tokio::fs::rename(&temporary, file)
        .await
        .map_err(|error| error.to_string())
}

fn failed_command(command: GroupCommand, problem: GroupProblem) -> Box<GroupEvent> {
    Box::new(match command {
        GroupCommand::Project(copy) => GroupEvent::ProjectResult {
            group: copy.audience.id,
            id: copy.id,
            result: Err(problem),
        },
        _ => GroupEvent::Problem(problem),
    })
}

async fn problem(events: &Sender<Event>, command: GroupCommand, problem: GroupProblem) {
    let _ = events
        .send(Event::Group(failed_command(command, problem)))
        .await;
}

fn now() -> Timestamp {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    Timestamp(i64::try_from(millis).unwrap_or(i64::MAX))
}

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).ok().map(|()| bytes)
}

struct Inner {
    record: GroupRecord,
    roster: Option<GroupState>,
    /// The whole group's lane. Replaced whole on every fold, never changed in
    /// place, so what helpers read (`GroupKnowledge`) shares it without a copy.
    view: Arc<KnowledgeView>,
    /// Two-person spaces this computer's person is in.
    pairs: std::collections::BTreeMap<Space, Arc<KnowledgeView>>,
    invites: InviteBook,
    /// Questions other computers asked this one, newest first (not saved).
    asks: Vec<AskRecord>,
    limiter: AskLimiter,
    /// When each other computer was last heard from (any successful exchange).
    last_seen: std::collections::BTreeMap<DeviceId, Timestamp>,
    /// When a request to each other computer last went unanswered (not saved).
    last_missed: std::collections::BTreeMap<DeviceId, Timestamp>,
    /// Computers whose last request went unanswered and that have not been heard
    /// from since. Kept as an exact order of events under this lock: two clock
    /// readings in the same millisecond cannot say which came first.
    away: BTreeSet<DeviceId>,
    /// Times "Help the group train" was turned on since the app started, so
    /// training notices an off-and-on however quick it was.
    help_turned_on: u64,
    /// Computers that recently did not answer, and until when they are skipped.
    quiet_until: std::collections::BTreeMap<DeviceId, Timestamp>,
    /// Chat jobs this computer answered for others, newest first (not saved).
    work_log: Vec<sovra_core::group::WorkRecord>,
    work_limiter: AskLimiter,
    /// Chat jobs running (or recently run) here for other computers.
    jobs: std::collections::BTreeMap<sovra_core::group::JobId, RunningJob>,
    /// Lane keys this computer holds (opened from its grants, or made here).
    lane_keys: std::collections::BTreeMap<OpHash, [u8; 32]>,
    /// Held keys nothing has been opened with yet. A copy of a key can open to
    /// 32 wrong bytes; one that later fails to open an item is dropped and
    /// another copy is tried.
    provisional_keys: BTreeSet<OpHash>,
    /// Computers that could not read the short "do we hold the same?" question
    /// (a Sovra from before it), and until when each is sent the full list of
    /// what this computer holds without being asked it again. Not saved.
    full_sync_until: std::collections::BTreeMap<DeviceId, Timestamp>,
    /// Other bytes this computer was handed under a key's id. Any member who may
    /// add can sign a grant, so two of them can give the same id different keys
    /// and seal items with each: every one is tried when opening. A key with
    /// spares is never used for new items (not everyone holds the same bytes).
    /// Not saved: rebuilt from the grants after a restart.
    spare_keys: std::collections::BTreeMap<OpHash, Vec<[u8; 32]>>,
    /// How many copies of each key had been looked at when `spare_keys` was last
    /// worked out, so the copies are only unsealed again when a new one arrives.
    copies_seen: std::collections::BTreeMap<OpHash, usize>,
    /// Plaintext of sealed operations already opened, by operation hash.
    opened: std::collections::BTreeMap<OpHash, KnowledgeBody>,
    /// The same-room code showing here, if any.
    short: Option<ShortInvite>,
    /// A same-room join this computer invited, waiting for both people's answers.
    pending_pair: Option<PendingPair>,
    /// A same-room join this computer started, waiting for its person's answer.
    joining: Option<CodeJoin>,
    /// Counts joins by link and their cancellations: a waiting join stops as soon
    /// as this is no longer the number it started with.
    join_run: u64,
    /// When this computer last finished catching up with the others.
    checked_at: Option<Timestamp>,
    /// Shared items on their way to each computer right now. A large document
    /// takes many seconds through a relay; a catch-up that starts meanwhile must
    /// not send the same thing again beside it and halve the speed of both.
    pushing: std::collections::BTreeMap<DeviceId, BTreeSet<OpHash>>,
    /// This computer's signed audit history, rebuilt from `record.audit` at start.
    audit: AuditLedger,
    /// Whether every saved entry verified. If not, nothing more is appended, so a
    /// tampered history is never extended or papered over.
    audit_checked: bool,
    /// Checked copies of the other computers' histories (`record.peer_audit`).
    fleet: GroupFleetAudit,
    /// One valid checkpoint per current member, retained until its history catches up.
    pending_checkpoints: std::collections::BTreeMap<DeviceId, (GroupId, SignedCheckpoint)>,
    /// Download/upload progress (0..=100) per shared file op.
    file_progress: std::collections::BTreeMap<OpHash, u8>,
    /// Lanes with un-refolded knowledge updates (empty means fold all when needed).
    dirty_lanes: BTreeSet<LaneId>,
    /// True once at least one full fold of the current group has completed.
    folded_once: bool,
    /// Cached `ContentHash -> Space` index for O(log C) `GetBlobChunk` authorization.
    chunk_index: std::collections::BTreeMap<ContentHash, Space>,
    /// Per-peer exponential backoff `(consecutive_failures, next_attempt_at)` for sync.
    peer_backoff: std::collections::BTreeMap<DeviceId, (u32, Timestamp)>,
    /// Consecutive TLS authentication failures per peer; stale IPs are pruned at threshold.
    auth_failures: std::collections::BTreeMap<DeviceId, u32>,
    /// Per-peer cooldown after returning `NotHelping` or timing out on `Work`.
    work_cooldown: std::collections::BTreeMap<DeviceId, Timestamp>,
    /// Last peer address list passed to `gossip_join` so steady-state sync skips redundant calls.
    last_gossip_peers: Option<(GroupId, Vec<PeerAddress>)>,
    /// Monotonic counter incremented on every snapshot passed to off-lock `persist_snapshot`.
    record_version: u64,
    /// Active `CPace` pairing session on the inviting side, if any.
    pending_pake: Option<PendingPake>,
}

/// Ephemeral `CPace` server-side pairing state cleared on drop.
struct PendingPake {
    joiner: DeviceId,
    shared_secret: [u8; 32],
    transcript: Vec<u8>,
}

impl Drop for PendingPake {
    fn drop(&mut self) {
        self.shared_secret.fill(0);
        std::hint::black_box(&self.shared_secret);
    }
}

impl Inner {
    /// The working state for `record` as read from the store, before it is folded.
    fn fresh(
        record: GroupRecord,
        me: &DeviceId,
        verifier: &(dyn SignatureVerifier + Send + Sync),
    ) -> Self {
        let legacy_origin = audit::origin_for(me);
        let origin = match record.group {
            Some(group)
                if record
                    .audit
                    .first()
                    .is_none_or(|entry| entry.body.origin != legacy_origin) =>
            {
                audit::origin_for_group(&group, me)
            }
            _ => legacy_origin,
        };
        let (audit, audit_checked) =
            match AuditLedger::restore(origin.clone(), record.audit.clone(), verifier) {
                Ok(ledger) => (ledger, true),
                Err(error) => {
                    tracing::warn!(%error, "saved audit history did not verify; not extending it");
                    (AuditLedger::new(origin), false)
                }
            };
        let mut record = record;
        record.audit_witnesses = audit::verified_marks(
            &audit,
            std::mem::take(&mut record.audit_witnesses),
            verifier,
        );
        record.asks.truncate(sovra_core::group::MAX_ASK_LOG);
        let asks = record.asks.clone();
        Self {
            record,
            roster: None,
            view: Arc::default(),
            pairs: std::collections::BTreeMap::new(),
            invites: InviteBook::default(),
            join_run: 0,
            checked_at: None,
            pushing: std::collections::BTreeMap::new(),
            asks,
            limiter: AskLimiter::default(),
            quiet_until: std::collections::BTreeMap::new(),
            last_seen: std::collections::BTreeMap::new(),
            last_missed: std::collections::BTreeMap::new(),
            away: BTreeSet::new(),
            help_turned_on: 0,
            work_log: Vec::new(),
            work_limiter: AskLimiter::default(),
            jobs: std::collections::BTreeMap::new(),
            lane_keys: std::collections::BTreeMap::new(),
            provisional_keys: BTreeSet::new(),
            full_sync_until: std::collections::BTreeMap::new(),
            spare_keys: std::collections::BTreeMap::new(),
            copies_seen: std::collections::BTreeMap::new(),
            opened: std::collections::BTreeMap::new(),
            short: None,
            pending_pair: None,
            joining: None,
            audit,
            audit_checked,
            // Restored once the roster is folded: see `Groups::settle_loaded`.
            fleet: GroupFleetAudit::default(),
            pending_checkpoints: std::collections::BTreeMap::new(),
            file_progress: std::collections::BTreeMap::new(),
            dirty_lanes: BTreeSet::new(),
            folded_once: false,
            chunk_index: std::collections::BTreeMap::new(),
            peer_backoff: std::collections::BTreeMap::new(),
            auth_failures: std::collections::BTreeMap::new(),
            work_cooldown: std::collections::BTreeMap::new(),
            last_gossip_peers: None,
            record_version: 0,
            pending_pake: None,
        }
    }
}

/// Whether `device` is, or once was, one of the group's computers: the only
/// computers whose audit histories are kept.
fn known_to(roster: &GroupState, device: &DeviceId) -> bool {
    roster.admits(device) || roster.former_devices.contains_key(device)
}

/// A same-room code: its secret, its digits (for `CPace`), its one-guess window and what it invites.
struct ShortInvite {
    secret: [u8; 16],
    digits: String,
    window: ShortCodeWindow,
    kind: InviteKind,
}

/// Inviting side of a same-room join, between "code was right" and "both matched".
struct PendingPair {
    joiner: DeviceId,
    person: PersonId,
    computer_name: String,
    address: PeerAddress,
    kind: InviteKind,
    /// This computer's person's answer, which the joiner's request waits for.
    answer: tokio::sync::watch::Sender<Option<bool>>,
}

/// Joining side of a same-room join.
struct CodeJoin {
    inviter: PeerAddress,
    group: GroupId,
    computer_name: String,
    client_confirm: Option<[u8; 32]>,
}

/// How long a joining computer listens for a nearby code.
const NEARBY_LISTEN_MS: u64 = 4_000;
/// How long either side waits for the other person to compare pictures.
const PICTURE_CHECK: Duration = Duration::from_millis(SHORT_CODE_LIFETIME_MS.unsigned_abs());

/// What one computer is sent of something new.
struct Parcel {
    to: PeerAddress,
    knowledge: Vec<KnowledgeOp>,
}

/// Maximum simultaneous borrowed AI jobs executed on one lending computer.
const MAX_CONCURRENT_BORROWED_JOBS: usize = 2;
/// Maximum socket addresses stored per peer address entry.
const MAX_PEER_ADDRS: usize = 16;
/// Maximum relay URL length accepted in a peer address entry.
const MAX_RELAY_URL_CHARS: usize = 256;
struct Groups {
    qr: Option<QrEncoder>,
    transport: Arc<dyn GroupTransport>,
    verifier: Arc<dyn SignatureVerifier + Send + Sync>,
    cipher: Arc<dyn GroupCipher>,
    store: Arc<dyn GroupStore>,
    blobs: BlobStore,
    events: Sender<Event>,
    knowledge: GroupKnowledge,
    spawn: Spawn,
    downloads: Option<Arc<std::path::Path>>,
    active_pairing: Arc<std::sync::Mutex<Option<u64>>>,
    inner: Mutex<Inner>,
    /// This group's place among the groups this computer is in.
    slot: u64,
    /// Whether the Groups page is showing this group.
    shown: std::sync::atomic::AtomicBool,
    /// Set once this computer has left the group and its place is given up.
    retired: std::sync::atomic::AtomicBool,
    /// Set when the saved record could not be read at start. Nothing is saved
    /// or removed while it is set, so the file on disk is never lost.
    unreadable: std::sync::atomic::AtomicBool,
    /// Whether a catch-up is running, and whether another was asked for meanwhile.
    syncing: std::sync::atomic::AtomicBool,
    resync_wanted: std::sync::atomic::AtomicBool,
    /// Wakes the background sync loop immediately when membership/keys/heads change.
    resync: tokio::sync::Notify,
    /// Tells the host that the list of groups may have changed.
    changed: Sender<()>,
    /// How many notes and documents this group held when it was last on
    /// screen; what it holds beyond that is new to its person.
    seen: std::sync::atomic::AtomicUsize,
    /// Serializes off-lock SQLite writes and stores the latest persisted `record_version`.
    save_gate: Mutex<u64>,
}

/// What a group worker shares with the others on this computer.
#[derive(Clone)]
struct Shared {
    transport: Arc<dyn GroupTransport>,
    qr: Option<QrEncoder>,
    events: Sender<Event>,
    knowledge: GroupKnowledge,
    spawn: Spawn,
    changed: Sender<()>,
    blobs: BlobStore,
    downloads: Option<Arc<std::path::Path>>,
    active_pairing: Arc<std::sync::Mutex<Option<u64>>>,
    uploads: Arc<Mutex<std::collections::BTreeMap<(GroupId, String), PendingUpload>>>,
}

impl Groups {
    async fn open(shared: Shared, store: Arc<dyn GroupStore>, slot: u64) -> Self {
        let Shared {
            transport,
            qr,
            events,
            knowledge,
            spawn,
            changed,
            blobs,
            downloads,
            active_pairing,
            uploads: _,
        } = shared;
        // "No group saved" and "the saved group could not be read" are different
        // things: the second must never be tidied away or written over.
        let (record, unreadable) = match store.load().await {
            Ok(record) => (record, false),
            Err(error) => {
                tracing::error!(%error, "saved group could not be read; leaving its file alone");
                (GroupRecord::default(), true)
            }
        };
        let verifier = transport.verifier();
        let cipher = transport.cipher();
        let inner = Inner::fresh(record, &transport.this_device(), verifier.as_ref());
        let groups = Self {
            qr,
            transport,
            verifier,
            cipher,
            store,
            blobs,
            events,
            knowledge,
            spawn,
            downloads,
            active_pairing,
            slot,
            shown: std::sync::atomic::AtomicBool::new(false),
            retired: std::sync::atomic::AtomicBool::new(false),
            unreadable: std::sync::atomic::AtomicBool::new(unreadable),
            syncing: std::sync::atomic::AtomicBool::new(false),
            resync_wanted: std::sync::atomic::AtomicBool::new(false),
            resync: tokio::sync::Notify::new(),
            changed,
            seen: std::sync::atomic::AtomicUsize::new(usize::MAX),
            save_gate: Mutex::new(0),
            inner: Mutex::new(inner),
        };
        {
            let mut inner = groups.inner.lock().await;
            groups.settle_loaded(&mut inner).await;
        }
        groups
    }

    /// Finishes a record just read from the store: invites, the fold, the keys
    /// kept from last time and the other computers' histories.
    async fn settle_loaded(&self, inner: &mut Inner) {
        // Links made before the last restart still work until they expire.
        inner.invites = InviteBook::restore(std::mem::take(&mut inner.record.invites), now());
        Self::keep_invites(inner);
        // Keys opened before the last restart, sealed to this computer.
        for (id, sealed) in &inner.record.lane_keys {
            if let Some(opened) = self.cipher.open_sealed(&sealed.0)
                && let Ok(bytes) = <[u8; 32]>::try_from(opened.as_slice())
            {
                inner.lane_keys.insert(*id, bytes);
            }
        }
        self.refold(inner).await;
        // Only histories of computers that are, or were, in the group are kept.
        // With no group there is no roster to judge by; what was saved is kept
        // as it was until there is one.
        let roster = inner.roster.clone();
        let known = move |device: &DeviceId| {
            roster
                .as_ref()
                .is_none_or(|roster| known_to(roster, device))
        };
        inner.fleet = GroupFleetAudit::restore_known(
            inner.record.group,
            &self.me(),
            inner.record.peer_audit.clone(),
            self.verifier.as_ref(),
            &known,
            inner.record.audit_forked.iter().copied(),
        );
    }

    /// Whether this worker's saved record could not be read at start. While it
    /// could not, nothing is saved and nothing is removed.
    fn is_unreadable(&self) -> bool {
        self.unreadable.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Reads the saved record again after a failed read. Returns whether this
    /// worker now holds what was saved.
    async fn retry_load(&self) -> bool {
        if !self.is_unreadable() {
            return true;
        }
        let record = match self.store.load().await {
            Ok(record) => record,
            Err(error) => {
                tracing::warn!(%error, "saved group still could not be read");
                return false;
            }
        };
        let mut inner = self.inner.lock().await;
        *inner = Inner::fresh(record, &self.me(), self.verifier.as_ref());
        self.settle_loaded(&mut inner).await;
        self.unreadable
            .store(false, std::sync::atomic::Ordering::SeqCst);
        true
    }

    fn me(&self) -> DeviceId {
        self.transport.this_device()
    }

    /// The group this worker holds, if it has one yet (or still).
    async fn group(&self) -> Option<GroupId> {
        self.inner.lock().await.record.group
    }

    /// Says `event` to the screen even when another group is showing.
    async fn tell(&self, event: GroupEvent) {
        let _ = self.events.send(Event::Group(Box::new(event))).await;
    }

    async fn emit(&self, event: GroupEvent) {
        // Something that went wrong is said wherever it happened: a share from a
        // chat into a group that is not on screen must not fail silently.
        if matches!(event, GroupEvent::Problem(_)) {
            self.tell(event).await;
            return;
        }
        if matches!(
            event,
            GroupEvent::Loaded { .. } | GroupEvent::Changed(_) | GroupEvent::LeftGroup
        ) {
            // The list of this computer's groups may read differently now.
            let _ = self.changed.try_send(());
        }
        // Only the group on screen speaks to the screen; the others carry on
        // quietly and say everything again when they are shown.
        if self.shown.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = self.events.send(Event::Group(Box::new(event))).await;
        }
    }

    /// Signs `event` with the device key and appends it to this computer's audit
    /// history. The caller persists. Does nothing if the saved history failed to
    /// verify at start.
    fn record_audit(&self, inner: &mut Inner, event: AuditEvent) {
        if !inner.audit_checked {
            return;
        }
        let me = self.me();
        let (seq, prev) = inner.audit.next_for(&me);
        let body = UnsignedEntry {
            origin: inner.audit.origin.clone(),
            author: me,
            seq,
            prev,
            at: now(),
            event,
        };
        let entry = body
            .clone()
            .sign_with(self.transport.sign(&body.signing_bytes()));
        match inner.audit.append(entry.clone(), self.verifier.as_ref()) {
            Ok(_) => inner.record.audit.push(entry),
            Err(error) => tracing::warn!(%error, "audit entry refused"),
        }
    }

    /// Broadcasts this computer's signed checkpoint, if it has a history to vouch for.
    async fn announce_checkpoint(&self) {
        let (group, checkpoint) = {
            let inner = self.inner.lock().await;
            let Some(group) = inner.record.group else {
                return;
            };
            if !inner.audit_checked || inner.audit.is_empty() {
                return;
            }
            (group, inner.audit.checkpoint())
        };
        let message = audit::AuditGossip::Checkpoint(SignedCheckpoint {
            signature: self.transport.sign(&checkpoint.signing_bytes()),
            signer: self.me(),
            checkpoint,
            cosignatures: Vec::new(),
        });
        self.transport
            .gossip_send(audit::audit_topic(&group), message.to_bytes())
            .await;
    }

    /// A broadcast on the audit topic: either a signed audit checkpoint / co-signature,
    /// or a signed [`GroupGossip`] heads / presence announcement for instant catch-up.
    async fn on_audit_gossip(self: &Arc<Self>, bytes: &[u8]) {
        if let Some(gossip) = GroupGossip::from_bytes(bytes) {
            if !gossip.verify(self.verifier.as_ref()) {
                return;
            }
            let sender = gossip.sender();
            if sender == self.me() {
                return;
            }
            let admitted = {
                let mut inner = self.inner.lock().await;
                let Some(group) = inner.record.group else {
                    return;
                };
                let ok = inner
                    .roster
                    .as_ref()
                    .is_some_and(|roster| roster.admits(&sender));
                if !ok {
                    return;
                }
                match &gossip {
                    GroupGossip::Heads {
                        group: msg_group,
                        lane,
                        count,
                        head,
                        ..
                    } if *msg_group == group => {
                        inner.last_seen.insert(sender, now());
                        inner.away.remove(&sender);
                        let lane_count = inner
                            .record
                            .knowledge
                            .iter()
                            .filter(|op| op.unsigned().lane == *lane)
                            .count() as u64;
                        let have_head = head
                            .is_none_or(|h| inner.record.knowledge.iter().any(|op| op.hash() == h));
                        (*count > lane_count || !have_head, false)
                    }
                    GroupGossip::Presence {
                        group: msg_group, ..
                    } if *msg_group == group => {
                        inner.last_seen.insert(sender, now());
                        inner.away.remove(&sender);
                        (false, true)
                    }
                    _ => return,
                }
            };
            if admitted.0 {
                let groups = self.clone();
                (self.spawn)(Box::pin(async move { groups.sync_all().await }));
            } else if admitted.1 {
                self.publish_presence().await;
            }
            return;
        }
        let Some(message) = audit::AuditGossip::from_bytes(bytes) else {
            return;
        };
        match message {
            audit::AuditGossip::Checkpoint(signed) => {
                let (verdict, group, author_address) = {
                    let mut inner = self.inner.lock().await;
                    let (Some(roster), Some(group)) = (inner.roster.clone(), inner.record.group)
                    else {
                        return;
                    };
                    if roster.owner_of(&signed.signer).is_none() {
                        return;
                    }
                    let me = self.me();
                    let verdict = inner.fleet.witness(&me, &signed, self.verifier.as_ref());
                    if matches!(verdict, audit::Witnessing::Behind) {
                        inner
                            .pending_checkpoints
                            .retain(|device, (pending_group, _)| {
                                *pending_group == group && roster.owner_of(device).is_some()
                            });
                        let pending = inner
                            .pending_checkpoints
                            .entry(signed.signer)
                            .or_insert_with(|| (group, signed.clone()));
                        if pending.1.checkpoint.size <= signed.checkpoint.size {
                            *pending = (group, signed.clone());
                        }
                    }
                    (
                        verdict,
                        group,
                        Self::address_of(&inner.record, signed.signer),
                    )
                };
                match verdict {
                    audit::Witnessing::Cosign(bytes) => {
                        self.cosign_checkpoint(group, signed, &bytes).await;
                    }
                    audit::Witnessing::Behind => {
                        // Identical gossip is deduplicated. Recheck the retained
                        // checkpoint after this and later bounded history syncs.
                        self.sync_audit(group, &author_address).await;
                    }
                    audit::Witnessing::Fork => {
                        self.keep_fork_warning().await;
                        self.publish_audit().await;
                    }
                    audit::Witnessing::Ignore => {}
                }
            }
            audit::AuditGossip::Cosigned {
                checkpoint,
                cosignature,
            } => {
                let kept = {
                    let mut inner = self.inner.lock().await;
                    let member = inner
                        .roster
                        .as_ref()
                        .is_some_and(|roster| roster.owner_of(&cosignature.witness).is_some());
                    if !member || cosignature.witness == self.me() {
                        return;
                    }
                    let Inner { audit, record, .. } = &mut *inner;
                    let kept = audit::accept_cosignature(
                        audit,
                        &mut record.audit_witnesses,
                        &checkpoint,
                        &cosignature,
                        self.verifier.as_ref(),
                    );
                    if kept {
                        self.persist(&inner).await;
                    }
                    kept
                };
                if kept {
                    self.publish_audit().await;
                }
            }
        }
    }

    /// Saves a rewrite just caught from a checkpoint, which leaves no entry
    /// behind as proof: without this the warning would be gone after a restart.
    async fn keep_fork_warning(&self) {
        let mut inner = self.inner.lock().await;
        if inner.record.audit_forked != *inner.fleet.forked() {
            Self::keep_fleet(&mut inner);
            self.persist(&inner).await;
        }
    }

    /// Copies the other computers' checked histories, and which of them were
    /// caught rewriting theirs, into the record, ready to be saved.
    fn keep_fleet(inner: &mut Inner) {
        inner.record.peer_audit = inner.fleet.all_entries();
        inner.record.audit_forked = inner.fleet.forked().clone();
    }

    async fn publish_audit(&self) {
        let summary = {
            let inner = self.inner.lock().await;
            inner.fleet.summarize(
                &inner.audit,
                inner.audit_checked,
                &inner.record.audit_witnesses,
            )
        };
        self.emit(GroupEvent::Audit(summary)).await;
    }

    async fn announce_heads(&self, group: GroupId, lane: LaneId, count: u64, head: Option<OpHash>) {
        let sender = self.me();
        let at = now();
        let mut msg = GroupGossip::Heads {
            group,
            lane,
            count,
            head,
            sender,
            at,
            sig: sovra_core::group::Signature([0; 64]),
        };
        let sig = self.transport.sign(&msg.signing_bytes());
        if let GroupGossip::Heads { sig: slot, .. } = &mut msg {
            *slot = sig;
        }
        self.transport
            .gossip_send(audit::audit_topic(&group), msg.to_bytes())
            .await;
    }

    async fn announce_presence(&self, group: GroupId) {
        let sender = self.me();
        let at = now();
        let mut msg = GroupGossip::Presence {
            group,
            sender,
            at,
            sig: sovra_core::group::Signature([0; 64]),
        };
        let sig = self.transport.sign(&msg.signing_bytes());
        if let GroupGossip::Presence { sig: slot, .. } = &mut msg {
            *slot = sig;
        }
        self.transport
            .gossip_send(audit::audit_topic(&group), msg.to_bytes())
            .await;
    }

    async fn refold(&self, inner: &mut Inner) {
        let verifier = self.verifier.as_ref();
        let roster = inner
            .record
            .group
            .map(|group| fold(group, &inner.record.membership, verifier));
        self.refold_with_roster(inner, roster).await;
    }

    async fn refold_with_roster(&self, inner: &mut Inner, roster: Option<GroupState>) {
        inner.roster = roster;
        // Other admins' invites are held only while both sides are admins.
        if let Some(roster) = inner.roster.clone() {
            let manages = |device: &DeviceId| {
                roster
                    .role_of(device)
                    .is_some_and(sovra_core::group::Role::manages)
            };
            inner.invites.forget_held(manages(&self.me()), manages);
            Self::keep_invites(inner);
            inner
                .record
                .addresses
                .retain(|addr| roster.admits(&addr.device));
        }
        let detached = self.preload_detached(inner).await;
        if let Some(roster) = inner.roster.clone() {
            let me = roster.owner_of(&self.me()).map(|member| member.person);
            let spaces = me.map_or_else(|| vec![Space::Group], |me| spaces_of(&roster, &me));
            let dirty = std::mem::take(&mut inner.dirty_lanes);
            let target_spaces: Vec<Space> = if !dirty.is_empty() && inner.folded_once {
                spaces
                    .iter()
                    .copied()
                    .filter(|space| dirty.contains(&space.lane(&roster.group)))
                    .collect()
            } else {
                spaces.clone()
            };
            let fold_spaces = if target_spaces.is_empty() {
                spaces
            } else {
                target_spaces
            };
            let mut views = self.fold_and_open(inner, &roster, &fold_spaces, &detached);
            for space in fold_spaces {
                if let Some(view) = views.remove(&space) {
                    if space == Space::Group {
                        inner.view = Arc::new(view);
                    } else {
                        inner.pairs.insert(space, Arc::new(view));
                    }
                }
            }
            inner.folded_once = true;
            // Drop any spaces this computer is no longer a member of.
            let allowed: BTreeSet<Space> = me
                .map_or_else(|| vec![Space::Group], |me| spaces_of(&roster, &me))
                .into_iter()
                .collect();
            inner.pairs.retain(|space, _| allowed.contains(space));
            // Rebuild O(log C) chunk authorization index for `GetBlobChunk`.
            let mut chunk_index = std::collections::BTreeMap::new();
            for view in std::iter::once(&inner.view).chain(inner.pairs.values()) {
                for file in view.files.values() {
                    if !matches!(file.status, sovra_core::group::DetailStatus::Redacted) {
                        for chunk in &file.manifest.chunks {
                            chunk_index.entry(*chunk).or_insert(view.space);
                        }
                        if let Some(preview) = file.manifest.preview_blob {
                            chunk_index.entry(preview).or_insert(view.space);
                        }
                    }
                }
                for project in view.live_projects.values() {
                    for file in project.files.values() {
                        if file.active {
                            for chunk in &file.manifest.chunks {
                                chunk_index.entry(*chunk).or_insert(view.space);
                            }
                            if let Some(preview) = file.manifest.preview_blob {
                                chunk_index.entry(preview).or_insert(view.space);
                            }
                        }
                    }
                }
            }
            let lanes = sovra_core::group::lane_map(&roster);
            for op in &inner.record.knowledge {
                if let KnowledgeBody::Detached { payload_hash, .. } = &op.unsigned().body
                    && let Some(space) = lanes.get(&op.unsigned().lane)
                {
                    chunk_index.entry(*payload_hash).or_insert(*space);
                }
            }
            inner.chunk_index = chunk_index;
            // Nothing is remembered about computers that are no longer in the group.
            inner.last_seen.retain(|device, _| roster.admits(device));
            inner.last_missed.retain(|device, _| roster.admits(device));
            inner.away.retain(|device| roster.admits(device));
            inner.quiet_until.retain(|device, _| roster.admits(device));
            inner.peer_backoff.retain(|device, _| roster.admits(device));
            inner
                .auth_failures
                .retain(|device, _| roster.admits(device));
            inner
                .work_cooldown
                .retain(|device, _| roster.admits(device));
            inner
                .pushing
                .retain(|device, sending| roster.admits(device) && !sending.is_empty());
        } else {
            inner.dirty_lanes.clear();
            inner.folded_once = false;
            inner.chunk_index.clear();
            inner.last_seen.clear();
            inner.last_missed.clear();
            inner.away.clear();
            inner.quiet_until.clear();
            inner.peer_backoff.clear();
            inner.auth_failures.clear();
            inner.work_cooldown.clear();
            inner.last_gossip_peers = None;
            inner.lane_keys.clear();
            inner.provisional_keys.clear();
            inner.spare_keys.clear();
            inner.copies_seen.clear();
            inner.record.lane_keys.clear();
            inner.opened.clear();
            inner.view = Arc::default();
            inner.pairs.clear();
        }
        // Refresh the fast non-async `Router::knows` admitted-device cache.
        let admitted: BTreeSet<DeviceId> = inner
            .roster
            .as_ref()
            .map(|roster| {
                roster
                    .people
                    .values()
                    .flat_map(|person| person.devices.keys().copied())
                    .collect()
            })
            .unwrap_or_default();
        self.knowledge.set_admitted(self.slot, admitted);
        // Pointer copies: the plaintext of every note and document is not
        // duplicated for the helpers' recall on each fold.
        let mut all = vec![Arc::clone(&inner.view)];
        all.extend(inner.pairs.values().map(Arc::clone));
        let mut visible = self.knowledge.0.write().await;
        if let Some(roster) = &inner.roster
            && roster.owner_of(&self.me()).is_some()
        {
            visible.insert(
                self.slot,
                VisibleGroup {
                    name: roster.name.clone(),
                    id: roster.group.to_hex(),
                    views: all,
                    members: roster
                        .people
                        .iter()
                        .map(|(id, m)| (*id, m.name.clone()))
                        .collect(),
                    departments: roster
                        .departments
                        .iter()
                        .map(|(id, dept)| (*id, dept.name.clone()))
                        .collect(),
                },
            );
        } else {
            visible.remove(&self.slot);
        }
    }

    /// Folds each space, opens any lane keys granted to this computer and any sealed
    /// or detached operations it can now read, and folds again when that revealed something.
    fn fold_and_open(
        &self,
        inner: &mut Inner,
        roster: &GroupState,
        spaces: &[Space],
        detached: &std::collections::BTreeMap<OpHash, Bytes>,
    ) -> std::collections::BTreeMap<Space, KnowledgeView> {
        let verifier = self.verifier.as_ref();
        let fold_all = |inner: &Inner| {
            spaces
                .iter()
                .map(|space| {
                    (
                        *space,
                        fold_space_with_membership(
                            roster,
                            &inner.record.membership,
                            *space,
                            &inner.record.knowledge,
                            verifier,
                            &inner.opened,
                        ),
                    )
                })
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let views = fold_all(inner);
        let (mut revealed, dropped) = self.open_keys(inner, roster, &views, detached);
        if dropped {
            // A key taken on trust just failed to open something: look at the
            // other copies of it, now that there is something to prove them on.
            revealed |= self.open_keys(inner, roster, &views, detached).0;
        }
        self.keep_lane_keys(inner);
        if revealed { fold_all(inner) } else { views }
    }

    /// Opens the lane keys granted to this computer and every sealed or detached
    /// operation they unlock. Returns whether anything new became readable, and
    /// whether a key held on trust was dropped as the wrong copy.
    fn open_keys(
        &self,
        inner: &mut Inner,
        roster: &GroupState,
        views: &std::collections::BTreeMap<Space, KnowledgeView>,
        detached: &std::collections::BTreeMap<OpHash, Bytes>,
    ) -> (bool, bool) {
        let me = self.me();
        let opens = |candidate: &[u8; 32], op: &KnowledgeOp| {
            let (key, ciphertext) = match &op.unsigned().body {
                KnowledgeBody::Sealed { key, ciphertext } => (key, ciphertext.as_slice()),
                KnowledgeBody::Detached { key, .. } => {
                    let blob = detached.get(&op.hash())?;
                    (key, blob.as_slice())
                }
                _ => return None,
            };
            let unsigned = op.unsigned();
            let aad = sealed_aad(&roster.group, &unsigned.lane, key, &unsigned.author);
            let plaintext = self.cipher.decrypt(candidate, &aad, ciphertext)?;
            serde_json::from_slice::<KnowledgeBody>(&plaintext).ok()
        };
        let sealed_under = |inner: &Inner, id: &OpHash| -> Vec<KnowledgeOp> {
            inner
                .record
                .knowledge
                .iter()
                .filter(|op| {
                    matches!(
                        &op.unsigned().body,
                        KnowledgeBody::Sealed { key, .. } | KnowledgeBody::Detached { key, .. }
                        if key == id
                    )
                })
                .cloned()
                .collect()
        };
        for view in views.values() {
            for (id, key) in &view.keys {
                let copies = key.copies_for(&me);
                let held = inner.lane_keys.get(id).copied();
                // One copy of a key already held has nothing to add; several are
                // unsealed once each time another arrives.
                if held.is_some()
                    && (copies.len() < 2 || inner.copies_seen.get(id) == Some(&copies.len()))
                {
                    continue;
                }
                let mut candidates: Vec<[u8; 32]> = Vec::new();
                for opened in copies
                    .iter()
                    .filter_map(|sealed| self.cipher.open_sealed(&sealed.0))
                    .filter_map(|opened| <[u8; 32]>::try_from(opened.as_slice()).ok())
                {
                    if !candidates.contains(&opened) {
                        candidates.push(opened);
                    }
                }
                inner.copies_seen.insert(*id, copies.len());
                let trusted = held.filter(|_| !inner.provisional_keys.contains(id));
                let chosen = if let Some(trusted) = trusted {
                    Some(trusted)
                } else if candidates.is_empty() {
                    None
                } else {
                    let sealed = sealed_under(inner, id);
                    if sealed.is_empty() {
                        inner.provisional_keys.insert(*id);
                        Some(held.unwrap_or(candidates[0]))
                    } else {
                        let proven = candidates
                            .iter()
                            .find(|candidate| {
                                sealed.iter().any(|op| opens(candidate, op).is_some())
                            })
                            .copied();
                        if proven.is_some() {
                            inner.provisional_keys.remove(id);
                        }
                        proven.or(held)
                    }
                };
                let Some(chosen) = chosen else {
                    continue;
                };
                inner.lane_keys.insert(*id, chosen);
                candidates.retain(|candidate| *candidate != chosen);
                if candidates.is_empty() {
                    inner.spare_keys.remove(id);
                } else {
                    inner.spare_keys.insert(*id, candidates);
                }
            }
        }
        let mut revealed = false;
        let mut failed = BTreeSet::new();
        for op in &inner.record.knowledge {
            if !matches!(
                &op.unsigned().body,
                KnowledgeBody::Sealed { .. } | KnowledgeBody::Detached { .. }
            ) {
                continue;
            }
            let (KnowledgeBody::Sealed { key, .. } | KnowledgeBody::Detached { key, .. }) =
                &op.unsigned().body
            else {
                continue;
            };
            let hash = op.hash();
            if inner.opened.contains_key(&hash) {
                continue;
            }
            let Some(lane_key) = inner.lane_keys.get(key).copied() else {
                continue;
            };
            if let Some(body) = opens(&lane_key, op) {
                inner.opened.insert(hash, body);
                inner.provisional_keys.remove(key);
                revealed = true;
            } else if let Some((spare, body)) = inner
                .spare_keys
                .get(key)
                .into_iter()
                .flatten()
                .find_map(|spare| opens(spare, op).map(|body| (*spare, body)))
            {
                // Sealed with the other bytes handed out under this id.
                inner.opened.insert(hash, body);
                revealed = true;
                if inner.provisional_keys.remove(key) {
                    // The copy taken on trust had opened nothing; this one has.
                    inner.lane_keys.insert(*key, spare);
                    if let Some(spares) = inner.spare_keys.get_mut(key) {
                        spares.retain(|other| *other != spare);
                        spares.push(lane_key);
                    }
                }
            } else if inner.provisional_keys.contains(key) {
                failed.insert(*key);
            }
        }
        // A copy taken on trust that opened nothing was the wrong one. Forget it;
        // the next pass picks a copy that does open what is there.
        let mut dropped = false;
        for id in failed {
            if inner.provisional_keys.remove(&id) {
                inner.lane_keys.remove(&id);
                inner.spare_keys.remove(&id);
                inner.copies_seen.remove(&id);
                dropped = true;
            }
        }
        (revealed, dropped)
    }

    /// Copies the keys this computer trusts into the record, each sealed to this
    /// computer itself, ready to be saved.
    fn keep_lane_keys(&self, inner: &mut Inner) {
        let me = self.me();
        let Inner {
            record,
            lane_keys,
            provisional_keys,
            ..
        } = inner;
        record
            .lane_keys
            .retain(|id, _| lane_keys.contains_key(id) && !provisional_keys.contains(id));
        for (id, key) in lane_keys.iter() {
            if provisional_keys.contains(id) || record.lane_keys.contains_key(id) {
                continue;
            }
            if let Some(sealed) = self.cipher.seal_for(&me, key) {
                record.lane_keys.insert(*id, Bytes::from(sealed));
            }
        }
    }

    /// The folded view of `space` (none when this computer is not in it).
    fn view_of<'a>(inner: &'a Inner, space: &Space) -> Option<&'a KnowledgeView> {
        match space {
            Space::Group => Some(&inner.view),
            Space::Pair { .. } | Space::Department { .. } => {
                inner.pairs.get(space).map(AsRef::as_ref)
            }
        }
    }

    /// The space a shared detail, artifact, template, file or live project lives in,
    /// among those this computer holds.
    fn space_holding(inner: &Inner, id: &OpHash) -> Option<Space> {
        std::iter::once(&inner.view)
            .chain(inner.pairs.values())
            .find(|view| {
                view.details.contains_key(id)
                    || view.artifacts.contains_key(id)
                    || view.templates.contains_key(id)
                    || view.files.contains_key(id)
                    || view.live_projects.values().any(|p| p.latest_op == *id)
            })
            .map(|view| view.space)
    }

    /// This computer's next knowledge operation, signed, on top of what it has folded.
    fn sign_next(&self, inner: &Inner, space: &Space, body: KnowledgeBody) -> Option<KnowledgeOp> {
        let unsigned = Self::view_of(inner, space)?.draft(self.me(), now(), body)?;
        Some(
            unsigned
                .clone()
                .sign(self.transport.sign(&unsigned.signing_bytes())),
        )
    }

    /// A grant of lane key `id` sealed to each of `devices` (skipping any that fail).
    fn grant_body(&self, id: OpHash, key: &[u8; 32], devices: &[DeviceId]) -> KnowledgeBody {
        KnowledgeBody::KeyGrant {
            key: id,
            grants: devices
                .iter()
                .filter_map(|device| {
                    self.cipher
                        .seal_for(device, key)
                        .map(|sealed| (*device, Bytes::from(sealed)))
                })
                .collect(),
        }
    }

    /// Makes sure this computer holds a lane key that every current computer has and
    /// no removed computer ever had, making a fresh one when needed (the rotation).
    /// Returns the key and any grant operations it had to add to the record.
    async fn ensure_key(
        &self,
        inner: &mut Inner,
        roster: &GroupState,
        space: &Space,
    ) -> Option<(OpHash, [u8; 32], Vec<KnowledgeOp>)> {
        // A Contributor adds with a key of its own that the readers hold; everyone
        // else with the space's key (see `KnowledgeView::key_for`).
        let (usable, audience) = Self::view_of(inner, space)?.key_for(roster, &self.me());
        // A key handed out with two different contents is read, never written
        // with: whichever bytes were used, someone would hold the other.
        let usable = usable
            .filter(|id| inner.lane_keys.contains_key(id) && !inner.spare_keys.contains_key(id));
        let (id, key) = if let Some(id) = usable {
            (id, inner.lane_keys[&id])
        } else {
            let key = self.cipher.random_key()?;
            let id = OpHash(self.cipher.random_key()?);
            inner.lane_keys.insert(id, key);
            self.keep_lane_keys(inner);
            (id, key)
        };
        let holders: BTreeSet<DeviceId> = Self::view_of(inner, space)?
            .keys
            .get(&id)
            .map(|lane_key| lane_key.grants.keys().copied().collect())
            .unwrap_or_default();
        let missing: Vec<DeviceId> = audience.difference(&holders).copied().collect();
        let mut added = Vec::new();
        if !missing.is_empty() {
            let op = self.sign_next(inner, space, self.grant_body(id, &key, &missing))?;
            inner.record.knowledge.push(op.clone());
            self.refold(inner).await;
            added.push(op);
        }
        Some((id, key, added))
    }

    /// Writes the record through the store. The file store does its work
    /// (serialise, write, flush to disk, rename) without ever yielding, which
    /// would hold one of the runtime's async threads for as long as the disk
    /// takes; so the thread is handed over as a blocking one for the duration
    /// and the other tasks carry on elsewhere.
    async fn save_record(
        &self,
        record: &GroupRecord,
    ) -> Result<(), sovra_core::group::GroupStoreError> {
        let handle = tokio::runtime::Handle::current();
        if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread {
            tokio::task::block_in_place(|| handle.block_on(self.store.save(record)))
        } else {
            self.store.save(record).await
        }
    }

    fn snapshot_record(inner: &mut Inner) -> (u64, GroupRecord) {
        inner.record_version = inner.record_version.wrapping_add(1);
        (inner.record_version, inner.record.clone())
    }

    /// Persists a previously cloned record snapshot strictly outside `inner.lock()`.
    /// Serialized by `save_gate`, skipping any snapshot superseded by a newer save.
    async fn persist_snapshot(&self, snapshot: (u64, GroupRecord)) -> Result<(), String> {
        if self.is_unreadable() {
            tracing::warn!("group record not saved: the saved one could not be read");
            return Ok(());
        }
        let mut latest = self.save_gate.lock().await;
        if snapshot.0 <= *latest {
            return Ok(());
        }
        let result = self.save_record(&snapshot.1).await;
        if result.is_ok() {
            *latest = snapshot.0;
        }
        drop(latest);
        match result {
            Ok(()) => Ok(()),
            Err(error) => {
                let message = error.to_string();
                tracing::warn!(%error, "group record not saved");
                self.emit(GroupEvent::Problem(GroupProblem::Other(message.clone())))
                    .await;
                Err(message)
            }
        }
    }

    async fn persist(&self, inner: &Inner) {
        if self.is_unreadable() {
            // What is in memory is an empty stand-in, not the saved group.
            tracing::warn!("group record not saved: the saved one could not be read");
            return;
        }
        let mut latest = self.save_gate.lock().await;
        if let Err(error) = self.save_record(&inner.record).await {
            tracing::warn!(%error, "group record not saved");
            self.emit(GroupEvent::Problem(GroupProblem::Other(error.to_string())))
                .await;
        } else if inner.record_version > *latest {
            *latest = inner.record_version;
        }
    }

    /// Everything shared in every space this computer is in, newest first.
    fn shared(inner: &Inner) -> SharedNow {
        let views: Vec<&KnowledgeView> = std::iter::once(&inner.view)
            .chain(inner.pairs.values())
            .map(AsRef::as_ref)
            .collect();
        let mut details: Vec<SharedDetail> = views
            .iter()
            .flat_map(|view| view.details.values().cloned())
            .collect();
        details.sort_by(|a, b| b.shared_at.cmp(&a.shared_at).then(b.id.cmp(&a.id)));
        let mut artifacts: Vec<SharedArtifact> = views
            .iter()
            .flat_map(|view| view.shared_artifacts())
            .collect();
        artifacts.sort_by(|a, b| {
            b.is_latest()
                .cmp(&a.is_latest())
                .then(b.shared_at.cmp(&a.shared_at))
                .then(b.id.cmp(&a.id))
        });
        let mut templates: Vec<sovra_core::group::SharedTemplate> = views
            .iter()
            .flat_map(|view| view.shared_templates())
            .collect();
        templates.sort_by(|a, b| {
            b.is_latest()
                .cmp(&a.is_latest())
                .then(b.shared_at.cmp(&a.shared_at))
                .then(b.id.cmp(&a.id))
        });
        let mut files: Vec<SharedFile> =
            views.iter().flat_map(|view| view.shared_files()).collect();
        files.sort_by(|a, b| {
            b.is_latest()
                .cmp(&a.is_latest())
                .then(b.shared_at.cmp(&a.shared_at))
                .then(b.id.cmp(&a.id))
        });
        let mut live_projects: Vec<sovra_core::group::LiveProjectState> = views
            .iter()
            .flat_map(|view| view.live_projects_list())
            .collect();
        live_projects.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then(a.project_uid.cmp(&b.project_uid))
        });
        SharedNow {
            details,
            artifacts,
            templates,
            files,
            live_projects,
        }
    }

    async fn publish_shared(&self, shared: SharedNow) {
        self.emit(GroupEvent::Knowledge(shared.details)).await;
        self.emit(GroupEvent::Artifacts(shared.artifacts)).await;
        self.emit(GroupEvent::Templates(shared.templates)).await;
        self.emit(GroupEvent::Files(shared.files)).await;
        self.emit(GroupEvent::LiveProjects(shared.live_projects))
            .await;
    }

    async fn publish_loaded(&self) {
        let (roster, shared, settings, recent, training_help) = {
            let inner = self.inner.lock().await;
            (
                inner.roster.clone(),
                Self::shared(&inner),
                inner.record.federated.clone(),
                inner.asks.clone(),
                inner.record.help_train,
            )
        };
        self.emit(GroupEvent::Loaded {
            this_computer: self.me(),
            group: roster,
        })
        .await;
        self.publish_shared(shared).await;
        self.emit(GroupEvent::Federated { settings, recent }).await;
        self.publish_answer_ready().await;
        self.emit(GroupEvent::TrainingHelp(training_help)).await;
        self.publish_work().await;
        self.publish_audit().await;
        self.publish_invites().await;
        self.publish_network(false).await;
    }

    /// Copies the invites worth keeping into the record, ready to be saved.
    fn keep_invites(inner: &mut Inner) {
        inner.record.invites = inner.invites.saved(now());
    }

    async fn publish_invites(&self) {
        let pending = self.inner.lock().await.invites.pending(now());
        self.emit(GroupEvent::Invites(pending)).await;
    }

    /// Tells the screen how this computer is connected: its reach, and the way
    /// messages travel to each computer it has an open connection to.
    async fn publish_network(&self, checking: bool) {
        let (peers, checked_at) = {
            let inner = self.inner.lock().await;
            (self.peers(&inner), inner.checked_at)
        };
        let routes = peers
            .iter()
            .filter_map(|peer| Some((peer.device, self.transport.route_to(&peer.device)?)))
            .collect();
        self.emit(GroupEvent::Network(GroupNetwork {
            reach: self.transport.reachability(),
            routes,
            checked_at,
            checking,
        }))
        .await;
    }

    /// "Help the group train": whether this computer may lend its processor to
    /// a run another computer of the group started. It is kept across restarts
    /// and says nothing about this computer's own runs: only an explicit start
    /// with the group lets others see a run's text.
    pub(super) async fn set_training_help(&self, on: bool) {
        {
            let mut inner = self.inner.lock().await;
            if on && !inner.record.help_train {
                inner.help_turned_on = inner.help_turned_on.wrapping_add(1);
            }
            inner.record.help_train = on;
            self.persist(&inner).await;
        }
        self.emit(GroupEvent::TrainingHelp(on)).await;
    }

    async fn publish_work(&self) {
        let (settings, recent) = {
            let inner = self.inner.lock().await;
            (inner.record.work, inner.work_log.clone())
        };
        self.emit(GroupEvent::Work { settings, recent }).await;
    }

    /// Helping side: starts answering a group member's chat job with this computer's
    /// AI, if the owner turned helping on. No tools; the answer grows in a buffer the
    /// asker reads with `WorkNext`; logged for the owner when it ends.
    async fn work(
        self: &Arc<Self>,
        from: DeviceId,
        id: sovra_core::group::JobId,
        job: sovra_core::group::ChatJob,
    ) -> PeerResponse {
        let refused = PeerResponse::Refused {
            reason: Refusal::NotHelping,
        };
        if sovra_core::group::check_job(&job).is_err() {
            return PeerResponse::Refused {
                reason: Refusal::Malformed,
            };
        }
        let open = self
            .knowledge
            .2
            .read()
            .expect("local model lock is never poisoned")
            .clone();
        let model = match open {
            Some(open) => open().await,
            None => None,
        };
        let Some(model) = model else {
            return refused;
        };
        let (asked_by, computer, running) = {
            let mut inner = self.inner.lock().await;
            let Some(roster) = inner.roster.clone() else {
                return refused;
            };
            if !inner.record.work.help_others
                || !roster.admits(&from)
                || inner.jobs.contains_key(&id)
                || !inner
                    .work_limiter
                    .allow_up_to(from, now(), sovra_core::group::JOBS_PER_MINUTE)
            {
                return refused;
            }
            // Forget finished jobs nobody read for a while.
            let stale = now().0.saturating_sub(JOB_KEEP_MS);
            inner
                .jobs
                .retain(|_, job| !(job.finished() && job.started.0 < stale));
            let active_jobs = inner.jobs.values().filter(|job| !job.finished()).count();
            if active_jobs >= MAX_CONCURRENT_BORROWED_JOBS {
                return refused;
            }
            let member = roster.owner_of(&from);
            let running = RunningJob::new(from);
            inner.jobs.insert(id, running.clone());
            (
                member.map(|m| m.name.clone()).unwrap_or_default(),
                member
                    .and_then(|m| m.devices.get(&from))
                    .map(|entry| entry.name.clone())
                    .unwrap_or_default(),
                running,
            )
        };
        let groups = self.clone();
        (self.spawn)(Box::pin(async move {
            let out = |text: &str| running.push(text);
            let result =
                tokio::time::timeout(JOB_TIMEOUT, model.answer(job, &out, &running.cancelled))
                    .await;
            let failed = match result {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some(error.to_string()),
                Err(_) => Some("it took too long".to_owned()),
            };
            let answered = failed.is_none() && running.has_words();
            running.finish(failed);
            {
                let mut inner = groups.inner.lock().await;
                sovra_core::group::log_work(
                    &mut inner.work_log,
                    sovra_core::group::WorkRecord {
                        asked_by,
                        computer,
                        at: now(),
                        answered,
                    },
                );
            }
            groups.publish_work().await;
        }));
        PeerResponse::WorkStarted
    }

    /// Helping side: the answer's words after `from`, waiting up to a second for more.
    async fn work_next(
        &self,
        from: DeviceId,
        id: sovra_core::group::JobId,
        offset: usize,
    ) -> PeerResponse {
        let running = {
            let inner = self.inner.lock().await;
            match inner.jobs.get(&id) {
                Some(job) if job.owner == from => job.clone(),
                _ => {
                    return PeerResponse::Refused {
                        reason: Refusal::NotHelping,
                    };
                }
            }
        };
        let changed = running.changed.notified();
        let progress = running.progress(offset);
        let progress = if progress.text.is_empty() && !progress.done {
            let _ = tokio::time::timeout(WORK_POLL, changed).await;
            running.progress(offset)
        } else {
            progress
        };
        PeerResponse::WorkProgress { progress }
    }

    /// Helping side: the asker stopped; stop generating at once.
    async fn work_cancel(&self, from: DeviceId, id: sovra_core::group::JobId) -> PeerResponse {
        let inner = self.inner.lock().await;
        if let Some(job) = inner.jobs.get(&id).filter(|job| job.owner == from) {
            job.cancelled
                .store(true, std::sync::atomic::Ordering::SeqCst);
            job.changed.notify_waiters();
        }
        PeerResponse::Accepted
    }

    async fn publish_changed(&self, roster: Option<GroupState>, shared: SharedNow) {
        if let Some(roster) = roster {
            self.emit(GroupEvent::Changed(roster)).await;
        }
        self.publish_shared(shared).await;
    }

    async fn publish_left(&self) {
        self.emit(GroupEvent::LeftGroup).await;
        self.publish_shared(SharedNow {
            details: Vec::new(),
            artifacts: Vec::new(),
            templates: Vec::new(),
            files: Vec::new(),
            live_projects: Vec::new(),
        })
        .await;
    }

    fn address_of(record: &GroupRecord, device: DeviceId) -> PeerAddress {
        record
            .addresses
            .iter()
            .find(|address| address.device == device)
            .cloned()
            .unwrap_or(PeerAddress {
                device,
                relay: None,
                addrs: Vec::new(),
            })
    }

    fn remember(record: &mut GroupRecord, address: PeerAddress) {
        record
            .addresses
            .retain(|known| known.device != address.device);
        record.addresses.push(address);
    }

    /// Keeps the address a computer gave for itself. An address naming any other
    /// computer is dropped: nobody may say where someone else lives. Relay URLs
    /// and socket address counts are capped so no peer can bloat the saved record.
    fn remember_own(record: &mut GroupRecord, from: DeviceId, mut address: PeerAddress) {
        if address.device == from {
            address.addrs.truncate(MAX_PEER_ADDRS);
            if address
                .relay
                .as_ref()
                .is_some_and(|relay| relay.len() > MAX_RELAY_URL_CHARS)
            {
                address.relay = None;
            }
            Self::remember(record, address);
        } else {
            tracing::debug!(peer = %from.fingerprint(), "ignored an address for another computer");
        }
    }

    /// Other computers currently in the roster, with the best known address.
    fn peers(&self, inner: &Inner) -> Vec<PeerAddress> {
        let me = self.me();
        inner
            .roster
            .iter()
            .flat_map(|roster| roster.people.values())
            .flat_map(|member| member.devices.keys().copied())
            .filter(|device| *device != me)
            .map(|device| Self::address_of(&inner.record, device))
            .collect()
    }

    /// Notes that `device` just answered or spoke to this computer.
    async fn saw(&self, device: DeviceId) {
        let mut inner = self.inner.lock().await;
        // Strangers may knock (a join starts from outside the group), but only
        // the group's own computers are kept track of, so what is remembered
        // here cannot be grown by anyone who merely saw an invite link.
        if inner
            .roster
            .as_ref()
            .is_some_and(|roster| roster.admits(&device))
        {
            inner.last_seen.insert(device, now());
            inner.away.remove(&device);
            inner.peer_backoff.remove(&device);
            inner.auth_failures.remove(&device);
        }
    }

    async fn publish_presence(&self) {
        let seen = self.inner.lock().await.last_seen.clone();
        self.emit(GroupEvent::Presence(seen)).await;
    }

    async fn ask(&self, to: &PeerAddress, request: PeerRequest) -> Result<PeerResponse, String> {
        self.ask_within(to, request, REQUEST_TIMEOUT).await
    }

    /// Like [`Self::ask`] with its own time limit: short for a small question,
    /// longer for a message that carries a model.
    async fn ask_within(
        &self,
        to: &PeerAddress,
        request: PeerRequest,
        limit: Duration,
    ) -> Result<PeerResponse, String> {
        let answer = match tokio::time::timeout(limit, self.transport.request(to, request)).await {
            Ok(Ok(response)) => {
                self.saw(to.device).await;
                return Ok(response);
            }
            Ok(Err(error)) => error.to_string(),
            Err(_) => "no answer in time".to_owned(),
        };
        // Remembered so another admin can tell this one is away (invites).
        self.record_miss(to.device, &answer).await;
        Err(answer)
    }

    async fn record_miss(&self, device: DeviceId, answer: &str) {
        let is_auth_failure = answer.contains("authentication failed");
        let mut pruned = false;
        let mut inner = self.inner.lock().await;
        if inner
            .roster
            .as_ref()
            .is_some_and(|roster| roster.admits(&device))
        {
            inner.last_missed.insert(device, now());
            inner.away.insert(device);
            if is_auth_failure {
                let count = inner.auth_failures.entry(device).or_insert(0);
                *count = count.saturating_add(1);
                if *count >= AUTH_FAILURE_PRUNE_THRESHOLD {
                    *count = 0;
                    if let Some(saved) = inner
                        .record
                        .addresses
                        .iter_mut()
                        .find(|addr| addr.device == device)
                        && !saved.addrs.is_empty()
                    {
                        tracing::info!(
                            peer = %device.fingerprint(),
                            cleared = saved.addrs.len(),
                            "pruned stale peer IP addresses after repeated TLS authentication failures"
                        );
                        saved.addrs.clear();
                        pruned = true;
                    }
                }
            }
        }
        let snapshot = pruned.then(|| Self::snapshot_record(&mut inner));
        drop(inner);
        if let Some(snapshot) = snapshot {
            let _ = self.persist_snapshot(snapshot).await;
        }
    }

    /// What each of `peers` is to be sent of `knowledge`, marked as on its way there.
    ///
    /// The caller still holds the lock under which it added the operations. Marked any
    /// later, a computer that catches up in between is handed a second copy.
    fn pack(inner: &mut Inner, peers: Vec<PeerAddress>, knowledge: &[KnowledgeOp]) -> Vec<Parcel> {
        peers
            .into_iter()
            .map(|to| {
                // A two-person space's history only ever goes to that pair's computers.
                let mut knowledge = match &inner.roster {
                    Some(roster) if !knowledge.is_empty() => {
                        Self::reachable(roster, knowledge.to_vec(), &to.device)
                    }
                    Some(_) | None => Vec::new(),
                };
                if !knowledge.is_empty() {
                    // Whatever is already on its way to this computer is left alone.
                    let on_the_way = inner.pushing.entry(to.device).or_default();
                    knowledge.retain(|op| on_the_way.insert(op.hash()));
                }
                Parcel { to, knowledge }
            })
            .collect()
    }

    /// Sends new operations to every other computer, each on its own owned task.
    fn broadcast(
        self: &Arc<Self>,
        group: GroupId,
        membership: &[MembershipOp],
        parcels: Vec<Parcel>,
    ) {
        for Parcel {
            to: peer,
            knowledge,
        } in parcels
        {
            if membership.is_empty() && knowledge.is_empty() {
                continue;
            }
            let groups = self.clone();
            let membership = membership.to_vec();
            (self.spawn)(Box::pin(async move {
                let sending: Vec<OpHash> = knowledge.iter().map(KnowledgeOp::hash).collect();
                let request = PeerRequest::Push {
                    group,
                    membership,
                    knowledge,
                };
                let sent = groups.ask_within(&peer, request, SYNC_TIMEOUT).await;
                {
                    let mut inner = groups.inner.lock().await;
                    if let Some(on_the_way) = inner.pushing.get_mut(&peer.device) {
                        for hash in &sending {
                            on_the_way.remove(hash);
                        }
                    }
                }
                if let Err(error) = sent {
                    tracing::debug!(%error, peer = %peer.device.fingerprint(), "push not delivered; sync will retry");
                }
            }));
        }
    }

    /// Only the operations whose space `device` belongs to.
    fn reachable(
        roster: &GroupState,
        ops: Vec<KnowledgeOp>,
        device: &DeviceId,
    ) -> Vec<KnowledgeOp> {
        let lanes = sovra_core::group::lane_map(roster);
        ops.into_iter()
            .filter(|op| {
                lanes
                    .get(&op.unsigned().lane)
                    .is_some_and(|space| space.reaches(roster, device))
            })
            .collect()
    }

    /// Adds operations this computer did not have. Returns whether anything changed.
    async fn merge(
        self: &Arc<Self>,
        membership: Vec<MembershipOp>,
        knowledge: Vec<KnowledgeOp>,
    ) -> bool {
        let mut inner = self.inner.lock().await;
        let have_membership: BTreeSet<_> = inner
            .record
            .membership
            .iter()
            .map(MembershipOp::hash)
            .collect();
        let have_knowledge: BTreeSet<_> = inner
            .record
            .knowledge
            .iter()
            .map(KnowledgeOp::hash)
            .collect();
        let mut changed = false;
        let mut dirty_lanes = BTreeSet::new();
        let mut membership_changed = false;
        for op in membership {
            if !have_membership.contains(&op.hash())
                && Some(op.unsigned.group) == inner.record.group
            {
                inner.record.membership.push(op);
                changed = true;
                membership_changed = true;
            }
        }
        // Keep only spaces this computer belongs to (judged with the roster as it now
        // stands, so a person added in the same batch counts).
        let roster = inner
            .record
            .group
            .map(|group| fold(group, &inner.record.membership, self.verifier.as_ref()));
        let knowledge = match &roster {
            Some(roster) => Self::reachable(roster, knowledge, &self.me()),
            None => Vec::new(),
        };
        for op in knowledge {
            if !have_knowledge.contains(&op.hash())
                && Some(op.unsigned().group) == inner.record.group
            {
                if matches!(&op.unsigned().body, KnowledgeBody::KeyGrant { .. }) {
                    membership_changed = true;
                }
                dirty_lanes.insert(op.unsigned().lane);
                inner.record.knowledge.push(op);
                changed = true;
            }
        }
        if !changed {
            return false;
        }
        if membership_changed {
            inner.dirty_lanes.clear();
        } else {
            inner.dirty_lanes.extend(dirty_lanes);
        }
        self.refold_with_roster(&mut inner, roster).await;
        let removed = inner
            .roster
            .as_ref()
            .is_some_and(|roster| !roster.admits(&self.me()));
        if removed {
            Self::forget_group(&mut inner);
            self.refold_with_roster(&mut inner, None).await;
        }
        let snapshot = Self::snapshot_record(&mut inner);
        let roster = inner.roster.clone();
        let shared = Self::shared(&inner);
        drop(inner);
        let _ = self.persist_snapshot(snapshot).await;
        if removed {
            self.publish_left().await;
        } else {
            self.publish_changed(roster, shared).await;
            if membership_changed {
                // Newly granted circle access or a role promotion makes older
                // history reachable right away; wake the sync loop immediately.
                self.resync_wanted
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                self.resync.notify_one();
            }
        }
        true
    }

    fn forget_group(inner: &mut Inner) {
        let record = &mut inner.record;
        record.group = None;
        record.membership.clear();
        record.knowledge.clear();
        record.addresses.clear();
        // Invites to a group this computer is no longer in admit nobody.
        record.invites.clear();
        inner.invites = InviteBook::default();
        Self::start_switched_off(inner);
    }

    /// What was allowed for one group says nothing about the next: a group that is
    /// made or joined starts with answering, asking, lending, borrowing and training
    /// help off, and with nothing ticked.
    fn start_switched_off(inner: &mut Inner) {
        let record = &mut inner.record;
        record.federated = sovra_core::group::FederatedSettings::default();
        record.work = sovra_core::group::WorkSettings::default();
        record.help_train = false;
        record.training_help = false;
        // Who asked what belonged to the group that was left.
        record.asks.clear();
        inner.asks.clear();
        inner.work_log.clear();
    }

    /// Asks every other computer what this one missed, and sends what they missed.
    ///
    /// One catch-up at a time: the periodic round, the reach watcher, opening
    /// Groups, "Check now" and a finished join can all ask at once, and two
    /// side by side would pull the same megabytes twice through a slow relay
    /// and make the "checking" light flicker. A request that arrives while one
    /// runs makes the running one go round once more.
    async fn sync_all(self: &Arc<Self>) {
        let order = std::sync::atomic::Ordering::SeqCst;
        self.resync_wanted.store(true, order);
        if self.syncing.swap(true, order) {
            return;
        }
        while self.resync_wanted.swap(false, order) {
            self.sync_once().await;
        }
        self.syncing.store(false, order);
        // A request that slipped in between the last check and the release.
        if self.resync_wanted.load(order) && !self.syncing.load(order) {
            Box::pin(self.sync_all()).await;
        }
    }

    async fn sync_once(self: &Arc<Self>) {
        let found = {
            let mut inner = self.inner.lock().await;
            let Some(group) = inner.record.group else {
                drop(inner);
                // Not in a group yet: the Join page still says whether this computer
                // is on the internet.
                self.publish_network(false).await;
                return;
            };
            let peers = self.peers(&inner);
            let gossip_changed = inner
                .last_gossip_peers
                .as_ref()
                .is_none_or(|(g, prev)| *g != group || *prev != peers);
            if gossip_changed {
                inner.last_gossip_peers = Some((group, peers.clone()));
            }
            let at = now();
            let active_peers: Vec<PeerAddress> = peers
                .iter()
                .filter(|peer| {
                    inner
                        .peer_backoff
                        .get(&peer.device)
                        .is_none_or(|(_, next_at)| at >= *next_at)
                })
                .cloned()
                .collect();
            Some((peers, active_peers, group, gossip_changed))
        };
        let Some((peers, active_peers, group, gossip_changed)) = found else {
            self.publish_network(false).await;
            return;
        };
        self.publish_network(true).await;
        // Keep the group's broadcast topic joined with everyone known, only calling
        // `gossip_join` when peers are newly added or changed.
        if gossip_changed {
            let handler: Arc<dyn GossipHandler> = Arc::new(GroupHandler(self.clone()));
            self.transport
                .gossip_join(
                    audit::audit_topic(&group),
                    peers.clone(),
                    handler,
                    self.spawn.clone(),
                )
                .await;
        }
        self.announce_checkpoint().await;
        self.announce_presence(group).await;
        // Every active computer at once: across the internet one that is switched off
        // backs off exponentially so we stop hammering it with dials.
        futures::future::join_all(active_peers.iter().map(|peer| async move {
            // A large history arrives over several rounds; stop once a round brings
            // nothing new.
            for _ in 0..MAX_SYNC_ROUNDS {
                if !self.sync_round(peer).await {
                    break;
                }
            }
        }))
        .await;
        self.inner.lock().await.checked_at = Some(now());
        // An admin computer that was off hears about invites made meanwhile.
        self.hand_over_invites().await;
        self.publish_presence().await;
        self.publish_network(false).await;
    }

    async fn record_peer_sync_failure(&self, device: DeviceId) {
        let mut inner = self.inner.lock().await;
        let entry = inner.peer_backoff.entry(device).or_insert((0, now()));
        let failures = entry.0.saturating_add(1);
        let shift = failures.saturating_sub(1).min(4);
        let delay = SYNC_BACKOFF_BASE_MS
            .saturating_mul(1i64 << shift)
            .min(SYNC_BACKOFF_MAX_MS);
        *entry = (failures, Timestamp(now().0.saturating_add(delay)));
    }

    /// One exchange with `peer`. Returns whether it brought anything new.
    async fn sync_round(self: &Arc<Self>, peer: &PeerAddress) -> bool {
        let Some(group) = self.inner.lock().await.record.group else {
            return false;
        };
        // First ask whether both hold the same, in a few bytes. Nearly every
        // round of a group at rest ends here, without either side listing
        // every operation it has.
        match self.holds_the_same(group, peer).await {
            HoldsSame::Same => {
                self.sync_audit(group, peer).await;
                return false;
            }
            HoldsSame::Unreachable => {
                self.record_peer_sync_failure(peer.device).await;
                return false;
            }
            HoldsSame::Different | HoldsSame::Fallback => {}
        }
        let (membership, knowledge) = {
            let inner = self.inner.lock().await;
            if inner.record.group != Some(group) {
                return false;
            }
            (
                inner
                    .record
                    .membership
                    .iter()
                    .map(MembershipOp::hash)
                    .collect::<BTreeSet<_>>(),
                inner
                    .record
                    .knowledge
                    .iter()
                    .map(KnowledgeOp::hash)
                    .collect::<BTreeSet<_>>(),
            )
        };
        let request = PeerRequest::Sync {
            group,
            membership,
            knowledge,
            from: self.transport.address(),
        };
        let changed = self.sync_ops(group, peer, request).await;
        self.sync_audit(group, peer).await;
        changed
    }

    /// Asks `peer` whether it holds what this computer holds.
    async fn holds_the_same(self: &Arc<Self>, group: GroupId, peer: &PeerAddress) -> HoldsSame {
        let request = {
            let mut inner = self.inner.lock().await;
            let at = now();
            if inner
                .full_sync_until
                .get(&peer.device)
                .is_some_and(|until| at < *until)
            {
                return HoldsSame::Fallback;
            }
            inner.full_sync_until.remove(&peer.device);
            let contributor_lanes = inner
                .roster
                .as_ref()
                .and_then(|roster| {
                    let role = roster.role_of(&self.me())?;
                    if role.writes() && !role.reads() {
                        let person = roster.owner_of(&self.me())?.person;
                        Some(authored_lane_digests(
                            roster,
                            &person,
                            &inner.record.knowledge,
                        ))
                    } else {
                        None
                    }
                })
                .unwrap_or_default();
            PeerRequest::SyncCheck {
                group,
                membership: Self::membership_digest(&inner.record),
                knowledge: sovra_core::group::knowledge_digests(&inner.record.knowledge),
                contributor_lanes,
                from: self.transport.address(),
            }
        };
        match tokio::time::timeout(REQUEST_TIMEOUT, self.transport.request(peer, request)).await {
            Ok(Ok(PeerResponse::SyncChecked { same })) => {
                self.saw(peer.device).await;
                if same {
                    HoldsSame::Same
                } else {
                    HoldsSame::Different
                }
            }
            Ok(Ok(PeerResponse::Refused {
                reason: Refusal::Malformed,
            })) => {
                self.saw(peer.device).await;
                // An older Sovra cannot read the question. Use the full list
                // with it, and ask again later in case it has been updated.
                self.inner.lock().await.full_sync_until.insert(
                    peer.device,
                    Timestamp(now().0.saturating_add(ASK_OLDER_AGAIN_MS)),
                );
                HoldsSame::Fallback
            }
            Ok(Err(sovra_core::group::TransportError::Unreachable(error))) => {
                self.record_miss(peer.device, &error).await;
                HoldsSame::Unreachable
            }
            Err(_) => {
                self.record_miss(peer.device, "no answer in time").await;
                HoldsSame::Unreachable
            }
            Ok(Ok(_)) => HoldsSame::Fallback,
            Ok(Err(error)) => {
                self.record_miss(peer.device, &error.to_string()).await;
                HoldsSame::Fallback
            }
        }
    }

    fn membership_digest(record: &GroupRecord) -> sovra_core::group::SetDigest {
        sovra_core::group::SetDigest::of(
            &record.membership.iter().map(MembershipOp::hash).collect(),
        )
    }

    async fn cosign_checkpoint(&self, group: GroupId, signed: SignedCheckpoint, bytes: &[u8]) {
        let reply = audit::AuditGossip::Cosigned {
            checkpoint: signed.checkpoint,
            cosignature: Cosignature {
                witness: self.me(),
                signature: self.transport.sign(bytes),
            },
        };
        self.transport
            .gossip_send(audit::audit_topic(&group), reply.to_bytes())
            .await;
    }

    async fn finish_pending_checkpoint(&self, group: GroupId, device: DeviceId) {
        let (signed, verdict) = {
            let mut inner = self.inner.lock().await;
            let Some((pending_group, signed)) = inner.pending_checkpoints.get(&device).cloned()
            else {
                return;
            };
            if pending_group != group
                || inner.record.group != Some(group)
                || inner
                    .roster
                    .as_ref()
                    .is_none_or(|roster| roster.owner_of(&device).is_none())
            {
                inner.pending_checkpoints.remove(&device);
                return;
            }
            let verdict = inner
                .fleet
                .witness(&self.me(), &signed, self.verifier.as_ref());
            if !matches!(verdict, audit::Witnessing::Behind) {
                inner.pending_checkpoints.remove(&device);
            }
            (signed, verdict)
        };
        match verdict {
            audit::Witnessing::Cosign(bytes) => self.cosign_checkpoint(group, signed, &bytes).await,
            audit::Witnessing::Fork => {
                self.keep_fork_warning().await;
                self.publish_audit().await;
            }
            audit::Witnessing::Behind | audit::Witnessing::Ignore => {}
        }
    }

    /// Fetches the audit entries this computer lacks from `peer` and keeps the ones
    /// that check out. Its own history is never written by anyone else.
    async fn sync_audit(&self, group: GroupId, peer: &PeerAddress) {
        let have = self.inner.lock().await.fleet.heads();
        let entries = match self.ask(peer, PeerRequest::AuditSync { group, have }).await {
            Ok(PeerResponse::AuditEntries { entries }) => entries,
            Ok(other) => {
                tracing::debug!(?other, "unexpected audit sync answer");
                return;
            }
            Err(error) => {
                tracing::debug!(%error, "audit sync skipped");
                return;
            }
        };
        let changed = {
            let mut inner = self.inner.lock().await;
            let forked_before = inner.fleet.forked().len();
            // Only computers that are, or were, in the group have a history worth
            // keeping; with no roster nobody does.
            let roster = inner.roster.clone();
            let known = move |device: &DeviceId| {
                roster
                    .as_ref()
                    .is_some_and(|roster| known_to(roster, device))
            };
            let added =
                inner
                    .fleet
                    .merge_known(&self.me(), entries, self.verifier.as_ref(), &known);
            let changed = added > 0 || inner.fleet.forked().len() != forked_before;
            if changed {
                // A caught rewrite is saved with its proof, so the warning is
                // still there after a restart.
                Self::keep_fleet(&mut inner);
                self.persist(&inner).await;
            }
            changed
        };
        if changed {
            self.publish_audit().await;
        }
        self.finish_pending_checkpoint(group, peer.device).await;
    }

    async fn sync_ops(
        self: &Arc<Self>,
        group: GroupId,
        peer: &PeerAddress,
        request: PeerRequest,
    ) -> bool {
        match self.ask_within(peer, request, SYNC_TIMEOUT).await {
            Ok(PeerResponse::Synced {
                membership: theirs,
                knowledge: their_knowledge,
                want_membership,
                want_knowledge,
            }) => {
                let changed = self.merge(theirs, their_knowledge).await;
                let mut pushed_more = false;
                if !want_membership.is_empty() || !want_knowledge.is_empty() {
                    let (wanted, wanted_knowledge) = {
                        let inner = self.inner.lock().await;
                        let wanted_m = inner
                            .record
                            .membership
                            .iter()
                            .filter(|op| want_membership.contains(&op.hash()))
                            .cloned()
                            .collect::<Vec<_>>();
                        // Prioritize KeyGrant ops first so newcomers can decrypt immediately.
                        let (grants, rest): (Vec<_>, Vec<_>) = inner
                            .record
                            .knowledge
                            .iter()
                            .filter(|op| want_knowledge.contains(&op.hash()))
                            .partition(|op| {
                                matches!(&op.unsigned().body, KnowledgeBody::KeyGrant { .. })
                            });
                        let wanted_k = take_within_budget(
                            grants.into_iter().chain(rest),
                            MAX_REPLY_KNOWLEDGE_BYTES,
                        );
                        (wanted_m, wanted_k)
                    };
                    if !wanted.is_empty() || !wanted_knowledge.is_empty() {
                        let push = PeerRequest::Push {
                            group,
                            membership: wanted,
                            knowledge: wanted_knowledge,
                        };
                        pushed_more = self.ask_within(peer, push, SYNC_TIMEOUT).await.is_ok();
                    }
                }
                changed || pushed_more
            }
            Ok(other) => {
                tracing::debug!(?other, "unexpected sync answer");
                false
            }
            Err(error) => {
                tracing::debug!(%error, peer = %peer.device.fingerprint(), "sync skipped");
                false
            }
        }
    }

    async fn command(self: &Arc<Self>, command: GroupCommand) {
        if self.is_unreadable() {
            // Opening Groups (or "Check now") reads the file again; anything else
            // is refused in words, so nothing is built on top of a lost record.
            let retry = matches!(command, GroupCommand::Load | GroupCommand::CheckNow);
            if !(retry && self.retry_load().await) {
                if retry {
                    self.publish_loaded().await;
                }
                self.tell(GroupEvent::Problem(unreadable_group())).await;
                return;
            }
            let _ = self.changed.try_send(());
        }
        match command {
            GroupCommand::Load => {
                self.inner.lock().await.peer_backoff.clear();
                self.publish_loaded().await;
                // Opening Groups is also "catch me up now", not in up to 20 seconds.
                let groups = self.clone();
                (self.spawn)(Box::pin(async move { groups.sync_all().await }));
            }
            GroupCommand::Create {
                name,
                your_name,
                computer_name,
            } => self.create(name, your_name, computer_name).await,
            GroupCommand::InviteComputer => self.invite(InviteKind::OwnDevice).await,
            GroupCommand::InvitePerson { name, role } => {
                self.invite(InviteKind::Person { name, role }).await;
            }
            GroupCommand::Join {
                link,
                computer_name,
            } => {
                // The inviting computer may be far away and switched off: joining
                // keeps trying on its own task so Cancel is heard meanwhile.
                let run = {
                    let mut inner = self.inner.lock().await;
                    inner.join_run = inner.join_run.wrapping_add(1);
                    inner.join_run
                };
                let groups = self.clone();
                (self.spawn)(Box::pin(async move {
                    groups.join(&link, computer_name, run).await;
                    // A join hands over as much history as fits in one message; fetch
                    // the rest (and meet the other computers) straight away.
                    groups.sync_all().await;
                }));
            }
            GroupCommand::ShowInvite { id } => self.show_invite(id).await,
            GroupCommand::CancelInvite { id } => self.cancel_invite(id).await,
            GroupCommand::CheckNow => {
                // An explicit manual check always bypasses offline backoff.
                self.inner.lock().await.peer_backoff.clear();
                let groups = self.clone();
                (self.spawn)(Box::pin(async move { groups.sync_all().await }));
            }
            // The host answers these: they are about which group, or about this
            // computer, not one group.
            GroupCommand::Project(_)
            | GroupCommand::Switch { .. }
            | GroupCommand::StartAnother
            | GroupCommand::SetRelay { .. }
            | GroupCommand::JoinLiveProject { .. }
            | GroupCommand::DownloadModel { .. } => {}
            GroupCommand::In { command, .. } => Box::pin(self.command(*command)).await,
            GroupCommand::ShowShortCode { kind } => self.show_short_code(kind).await,
            GroupCommand::JoinWithCode {
                code,
                computer_name,
            } => {
                // Listening for nearby computers takes seconds; keep commands flowing.
                let groups = self.clone();
                (self.spawn)(Box::pin(async move {
                    groups.join_with_code(&code, computer_name).await;
                }));
            }
            GroupCommand::ConfirmCode { matches } => self.confirm_code(matches).await,
            GroupCommand::CancelPairing => {
                let answer = {
                    let mut inner = self.inner.lock().await;
                    // Stops a join by link that is still waiting for an answer.
                    inner.join_run = inner.join_run.wrapping_add(1);
                    inner.short = None;
                    inner.joining = None;
                    inner.pending_pake = None;
                    inner.pending_pair.take().map(|pending| pending.answer)
                };
                if let Some(answer) = answer {
                    answer.send_replace(Some(false));
                }
                self.transport.set_pairing_open(None);
                {
                    let mut active = self.active_pairing.lock().expect("active pairing lock");
                    if *active == Some(self.slot) {
                        *active = None;
                    }
                }
                self.emit(GroupEvent::Pairing(PairingStep::Cancel)).await;
            }
            GroupCommand::Rename { name } => self.membership(MembershipBody::Rename { name }).await,
            GroupCommand::SetDepartment {
                slug,
                name,
                members,
            } => {
                self.membership(MembershipBody::SetDepartment {
                    slug,
                    name,
                    members,
                })
                .await;
            }
            GroupCommand::ShareInDepartment {
                department,
                text,
                about,
            } => {
                let space = Space::Department { id: department };
                let member_now = {
                    let inner = self.inner.lock().await;
                    inner.roster.as_ref().is_some_and(|roster| {
                        roster
                            .owner_of(&self.me())
                            .is_some_and(|m| space.includes_now(roster, &m.person))
                    })
                };
                if member_now {
                    self.knowledge(
                        space,
                        KnowledgeBody::Share {
                            text,
                            about,
                            valid_at: None,
                            replaces: Vec::new(),
                        },
                    )
                    .await;
                } else {
                    self.emit(GroupEvent::Problem(GroupProblem::Other(
                        "You're not in that department, so you can't share there.".into(),
                    )))
                    .await;
                }
            }
            GroupCommand::ChangeRole { person, role } => {
                self.membership(MembershipBody::ChangeRole { person, role })
                    .await;
            }
            GroupCommand::RemoveComputer { device } => {
                self.membership(MembershipBody::RemoveDevice { device })
                    .await;
            }
            GroupCommand::RemovePerson { person } => {
                self.membership(MembershipBody::RemovePerson { person })
                    .await;
            }
            GroupCommand::Leave => {
                let person = {
                    let inner = self.inner.lock().await;
                    inner
                        .roster
                        .as_ref()
                        .and_then(|roster| roster.owner_of(&self.me()))
                        .map(|member| member.person)
                };
                match person {
                    Some(person) => {
                        self.membership(MembershipBody::RemovePerson { person })
                            .await;
                    }
                    None => self.emit(GroupEvent::LeftGroup).await,
                }
            }
            GroupCommand::Share { text, about, with } => {
                let space = self.space_with(with).await;
                self.knowledge_in(
                    space,
                    KnowledgeBody::Share {
                        text,
                        about,
                        valid_at: None,
                        replaces: Vec::new(),
                    },
                )
                .await;
            }
            GroupCommand::Correct { details, text } => {
                let space = self.space_of(&details).await;
                self.knowledge_in(
                    space,
                    KnowledgeBody::Share {
                        text,
                        about: Vec::new(),
                        valid_at: None,
                        replaces: details,
                    },
                )
                .await;
            }
            GroupCommand::Agree { detail } => {
                let space = self.space_of(&[detail]).await;
                self.knowledge_in(space, KnowledgeBody::Corroborate { detail })
                    .await;
            }
            GroupCommand::Withdraw { detail } => {
                let space = self.space_of(&[detail]).await;
                self.knowledge_in(space, KnowledgeBody::Withdraw { detail })
                    .await;
            }
            GroupCommand::Erase { detail } => {
                let space = self.space_of(&[detail]).await;
                self.knowledge_in(space, KnowledgeBody::Redact { detail })
                    .await;
            }
            GroupCommand::AskGroup { question } => {
                // Waiting on other computers must not hold up the next command.
                let groups = self.clone();
                (self.spawn)(Box::pin(async move {
                    let answers = groups
                        .ask_peers(&question, true)
                        .await
                        .into_iter()
                        .map(|(_, answer)| answer)
                        .collect();
                    groups.emit(GroupEvent::Answers { question, answers }).await;
                }));
            }
            GroupCommand::ShareTemplate {
                template,
                with,
                space,
                request_id,
            } => {
                let space = match space {
                    Some(space) => Ok(space),
                    None => self.space_with(with).await,
                };
                let space = match space {
                    Ok(space) => space,
                    Err(problem) => {
                        self.report_share_problem(request_id, problem).await;
                        return;
                    }
                };
                if let Err(problem) = self
                    .save_knowledge_with_key(
                        space,
                        KnowledgeBody::ShareTemplate {
                            template,
                            replaces: Vec::new(),
                        },
                        None,
                        request_id,
                        None,
                    )
                    .await
                {
                    self.report_share_problem(request_id, problem).await;
                }
            }
            GroupCommand::SetWork(settings) => {
                {
                    let mut inner = self.inner.lock().await;
                    inner.record.work = settings;
                    self.persist(&inner).await;
                }
                self.publish_work().await;
                let _ = self.changed.try_send(());
            }
            GroupCommand::SetFederated(settings) => self.set_federated(settings).await,
            GroupCommand::ListAnswerChoices { search, after } => {
                self.list_answer_choices(search, after).await;
            }
            GroupCommand::SetAnswerDetail { id, on } => self.set_answer_detail(id, on).await,
            GroupCommand::AnswerNoticeRead => self.answer_notice_read().await,
            GroupCommand::SetTrainingHelp(on) => self.set_training_help(on).await,
            GroupCommand::ShareArtifact {
                title,
                kind,
                language,
                content,
                new_version_of,
                local_id,
                with,
                space,
                request_id,
            } => {
                let target = match (new_version_of, space) {
                    (Some(original), space) => self.place_of_version(&original, space).await,
                    (None, Some(space)) => Ok((space, Vec::new())),
                    (None, None) => (self.space_with(with).await).map(|space| (space, Vec::new())),
                };
                let (target_space, replaces) = match target {
                    Ok(target) => target,
                    Err(problem) => {
                        self.report_share_problem(request_id, problem).await;
                        return;
                    }
                };
                if let Err(problem) = self
                    .save_knowledge_with_key(
                        target_space,
                        KnowledgeBody::ShareArtifact {
                            title,
                            kind,
                            language,
                            content: content.into(),
                            replaces,
                            origin: local_id,
                        },
                        None,
                        request_id,
                        None,
                    )
                    .await
                {
                    self.report_share_problem(request_id, problem).await;
                }
            }
            GroupCommand::ShareFile {
                path,
                file_name,
                mime_type,
                caption,
                space,
                request_id,
            } => {
                let groups = self.clone();
                (self.spawn)(Box::pin(async move {
                    groups
                        .share_file(path, file_name, mime_type, caption, space, request_id)
                        .await;
                }));
            }
            GroupCommand::FetchFile { id } => {
                let groups = self.clone();
                (self.spawn)(Box::pin(async move {
                    if let Err(error) = groups.fetch_file(id).await {
                        groups
                            .emit(GroupEvent::Problem(GroupProblem::Other(error)))
                            .await;
                    }
                }));
            }
            GroupCommand::SaveFileLocally { id, target_path } => {
                let groups = self.clone();
                (self.spawn)(Box::pin(async move {
                    // Both outcomes are said on screen where they happen.
                    let _ = groups.save_file_locally(id, target_path).await;
                }));
            }
            // The runtime answers this before it gets here. A group has no projects to
            // read, and must not send words that nobody checked against one.
            GroupCommand::ShareProjectLive { request_id, .. } => {
                self.report_share_problem(
                    request_id,
                    GroupProblem::Other("Open the project on this computer to share it.".into()),
                )
                .await;
            }
        }
    }

    /// Shows a six-digit code and tells computers on this network a code is showing.
    async fn show_short_code(self: &Arc<Self>, kind: InviteKind) {
        let mut inner = self.inner.lock().await;
        let Some(roster) = inner.roster.clone() else {
            drop(inner);
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "Create or join a group first.".into(),
            )))
            .await;
            return;
        };
        if matches!(kind, InviteKind::Person { .. })
            && !roster
                .role_of(&self.me())
                .is_some_and(sovra_core::group::Role::manages)
        {
            drop(inner);
            self.emit(GroupEvent::Problem(GroupProblem::NotAllowed))
                .await;
            return;
        }
        if !self.transport.supports_nearby_pairing() {
            drop(inner);
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "Nearby discovery is unavailable. Choose Create invite link and share the link privately instead.".into(),
            )))
            .await;
            return;
        }
        let Some(random) = random::<4>() else {
            drop(inner);
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "This computer couldn't make a secure code. Try again.".into(),
            )))
            .await;
            return;
        };
        let (digits, shown) = format_code(u32::from_le_bytes(random));
        let window = ShortCodeWindow::open(now());
        let expires_at = window.expires_at;
        inner.short = Some(ShortInvite {
            secret: short_code_secret(&digits),
            digits: digits.clone(),
            window,
            kind,
        });
        drop(inner);
        *self.active_pairing.lock().expect("active pairing lock") = Some(self.slot);
        self.transport.set_pairing_open(Some(code_hint(&digits)));
        self.emit(GroupEvent::ShortCodeReady {
            code: shown,
            expires_at,
        })
        .await;
        // Stop announcing when the code runs out, unless a newer code replaced it.
        let groups = self.clone();
        (self.spawn)(Box::pin(async move {
            tokio::time::sleep(PICTURE_CHECK).await;
            let mut inner = groups.inner.lock().await;
            if inner
                .short
                .as_ref()
                .is_some_and(|short| short.window.expires_at == expires_at)
            {
                inner.short = None;
                groups.transport.set_pairing_open(None);
                let mut active = groups.active_pairing.lock().expect("active pairing lock");
                if *active == Some(groups.slot) {
                    *active = None;
                }
            }
        }));
    }

    /// Creates a one-time invite link directly (used by paired phones).
    pub(super) async fn create_invite_direct(
        self: &Arc<Self>,
        kind: InviteKind,
    ) -> Result<(InviteId, String, Timestamp), String> {
        let (roster, invite) = {
            let mut inner = self.inner.lock().await;
            let me = self.me();
            let Some(roster) = inner.roster.clone() else {
                return Err("Create or join a group first.".into());
            };
            if matches!(kind, InviteKind::Person { .. })
                && !roster
                    .role_of(&me)
                    .is_some_and(sovra_core::group::Role::manages)
            {
                return Err("Only an admin can invite people.".into());
            }
            if let InviteKind::Person { name, .. } = &kind
                && !sovra_core::group::valid_name(name)
            {
                return Err(format!(
                    "Type their name first (up to {} characters).",
                    sovra_core::group::MAX_NAME_CHARS
                ));
            }
            let secret = random::<16>()
                .ok_or_else(|| "This computer couldn't make a secure invite.".to_owned())?;
            let at = now();
            inner.invites.prune(at);
            let invite = Invite::new(roster.group, kind, secret, at);
            inner.invites.issue(invite.clone());
            Self::keep_invites(&mut inner);
            self.persist(&inner).await;
            (roster, invite)
        };
        let id = InviteId::of(&invite);
        self.hand_over_invites().await;
        let link = self.build_join_link(&roster, &invite).await?;
        self.publish_invites().await;
        Ok((id, link, invite.expires_at))
    }

    /// Creates a same-room 6-digit pairing code directly (used by paired phones).
    pub(super) async fn create_short_code_direct(
        self: &Arc<Self>,
        kind: InviteKind,
    ) -> Result<(String, Timestamp), String> {
        let (shown, expires_at, hint) = {
            let mut inner = self.inner.lock().await;
            let Some(roster) = inner.roster.clone() else {
                return Err("Create or join a group first.".into());
            };
            if matches!(kind, InviteKind::Person { .. })
                && !roster
                    .role_of(&self.me())
                    .is_some_and(sovra_core::group::Role::manages)
            {
                return Err("Only an admin can invite people.".into());
            }
            let random = random::<4>()
                .ok_or_else(|| "This computer couldn't make a secure code.".to_owned())?;
            let (digits, shown) = format_code(u32::from_le_bytes(random));
            let window = ShortCodeWindow::open(now());
            let expires_at = window.expires_at;
            let hint = code_hint(&digits);
            inner.short = Some(ShortInvite {
                secret: short_code_secret(&digits),
                digits,
                window,
                kind,
            });
            (shown, expires_at, hint)
        };
        *self.active_pairing.lock().expect("active pairing lock") = Some(self.slot);
        self.transport.set_pairing_open(Some(hint));
        self.emit(GroupEvent::ShortCodeReady {
            code: shown.clone(),
            expires_at,
        })
        .await;
        let groups = self.clone();
        (self.spawn)(Box::pin(async move {
            tokio::time::sleep(PICTURE_CHECK).await;
            let mut inner = groups.inner.lock().await;
            if inner
                .short
                .as_ref()
                .is_some_and(|short| short.window.expires_at == expires_at)
            {
                inner.short = None;
                groups.transport.set_pairing_open(None);
                let mut active = groups.active_pairing.lock().expect("active pairing lock");
                if *active == Some(groups.slot) {
                    *active = None;
                }
            }
        }));
        Ok((shown, expires_at))
    }

    /// Joining side: returns the emoji SAS when a nearby computer accepts the code.
    pub(super) async fn join_with_code_returning_sas(
        &self,
        code: &str,
        computer_name: String,
    ) -> Option<sovra_core::group::ShortAuthString> {
        let Some(digits) = normalise_code(code) else {
            self.emit(GroupEvent::Problem(GroupProblem::BadInvite))
                .await;
            return None;
        };
        if self.inner.lock().await.record.group.is_some() {
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "This computer is already in a group. Leave it first.".into(),
            )))
            .await;
            return None;
        }
        if !sovra_core::group::valid_name(&computer_name) {
            self.emit(GroupEvent::Problem(unnamed_computer())).await;
            return None;
        }
        let Some(person) = random::<32>() else {
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "This computer couldn't make a secure key. Try again.".into(),
            )))
            .await;
            return None;
        };
        let hint = code_hint(&digits);
        let nearby = self.transport.nearby_pairing(hint, NEARBY_LISTEN_MS).await;
        let me = self.me();
        let secret = short_code_secret(&digits);
        let mut answered = false;
        for candidate in nearby {
            // Try CPace password-authenticated pairing first with a fresh scalar per candidate.
            let pake_scalar = random::<32>();
            if let Some(mut scalar) = pake_scalar {
                let context = code_transcript(&candidate.device, &me);
                if let Some(client_share) =
                    self.cipher.cpace_public_share(&digits, &context, &scalar)
                {
                    let start = PeerRequest::PakeStart {
                        group: None,
                        hint,
                        peer_share: Bytes::from(client_share.to_vec()),
                        person: PersonId(person),
                        computer_name: computer_name.clone(),
                        from: self.transport.address(),
                    };
                    match self.ask(&candidate, start).await {
                        Ok(PeerResponse::PakeChallenge {
                            group,
                            server_share,
                            server_confirm,
                            ..
                        }) => {
                            answered = true;
                            let server_bytes: Option<[u8; 32]> =
                                server_share.as_slice().try_into().ok();
                            if let Some(server_arr) = server_bytes
                                && let Some(shared) = self.cipher.cpace_finish(
                                    &digits,
                                    &context,
                                    &scalar,
                                    &server_arr,
                                )
                            {
                                scalar.fill(0);
                                let transcript = sovra_core::group::cpace_transcript(
                                    Some(&group),
                                    hint,
                                    &candidate.device,
                                    &me,
                                    &server_arr,
                                    &client_share,
                                );
                                if sovra_core::group::verify_cpace_confirm(
                                    &shared,
                                    "server",
                                    &transcript,
                                    &server_confirm,
                                ) {
                                    let client_confirm = sovra_core::group::cpace_confirm_mac(
                                        &shared,
                                        "client",
                                        &transcript,
                                    );
                                    let sas_key =
                                        sovra_core::group::cpace_sas_bytes(&shared, &transcript);
                                    let pictures =
                                        short_auth_string(&sas_key, &candidate.device, &me);
                                    self.inner.lock().await.joining = Some(CodeJoin {
                                        inviter: candidate,
                                        group,
                                        computer_name,
                                        client_confirm: Some(client_confirm),
                                    });
                                    *self.active_pairing.lock().expect("active pairing lock") =
                                        Some(self.slot);
                                    self.emit(GroupEvent::Pairing(PairingStep::PeerConnected))
                                        .await;
                                    self.emit(GroupEvent::Pairing(PairingStep::CodeReady(
                                        pictures.clone(),
                                    )))
                                    .await;
                                    return Some(pictures);
                                }
                            }
                            scalar.fill(0);
                        }
                        Ok(PeerResponse::Refused {
                            reason: Refusal::Malformed,
                        }) => {
                            answered = true;
                            scalar.fill(0);
                            // Peer runs older code without CPace; fall through to legacy JoinByCode.
                        }
                        _ => {
                            scalar.fill(0);
                            continue;
                        }
                    }
                }
            }
            let request = PeerRequest::JoinByCode {
                proof: invite_proof(&secret, &code_transcript(&candidate.device, &me)),
                person: PersonId(person),
                computer_name: computer_name.clone(),
                from: self.transport.address(),
            };
            let Ok(response) = self.ask(&candidate, request).await else {
                continue;
            };
            answered = true;
            if let PeerResponse::CodeCheck { group, .. } = response {
                let pictures = short_auth_string(
                    &join_transcript(&candidate.device, &me, &group),
                    &candidate.device,
                    &me,
                );
                self.inner.lock().await.joining = Some(CodeJoin {
                    inviter: candidate,
                    group,
                    computer_name,
                    client_confirm: None,
                });
                *self.active_pairing.lock().expect("active pairing lock") = Some(self.slot);
                self.emit(GroupEvent::Pairing(PairingStep::PeerConnected))
                    .await;
                self.emit(GroupEvent::Pairing(PairingStep::CodeReady(
                    pictures.clone(),
                )))
                .await;
                return Some(pictures);
            }
        }
        if !answered {
            self.discovery_unavailable().await;
            return None;
        }
        self.emit(GroupEvent::Pairing(PairingStep::Failed(
            PairingFailure::Refused,
        )))
        .await;
        self.emit(GroupEvent::Problem(GroupProblem::Other(
            "That code didn't match. Ask for a new code and type it again.".into(),
        )))
        .await;
        None
    }

    /// Joining side: finds the nearby computer showing this code and starts the
    /// picture check with it.
    async fn join_with_code(&self, code: &str, computer_name: String) {
        let _ = self.join_with_code_returning_sas(code, computer_name).await;
    }

    async fn discovery_unavailable(&self) {
        self.emit(GroupEvent::Pairing(PairingStep::Failed(
            PairingFailure::Unreachable,
        )))
        .await;
        self.emit(GroupEvent::Problem(GroupProblem::Other(
            "Couldn't find the other computer. This network may block nearby discovery. Ask for an invite link, then select Invite link and paste it here.".into(),
        )))
        .await;
    }

    /// "They match" / "They don't", on either computer.
    async fn confirm_code(self: &Arc<Self>, matches: bool) {
        let (inviting, joining) = {
            let mut inner = self.inner.lock().await;
            let inviting = inner.pending_pair.as_ref().map(|pending| {
                pending.answer.send_replace(Some(matches));
            });
            (inviting.is_some(), inner.joining.take())
        };
        self.emit(GroupEvent::Pairing(PairingStep::ConfirmedHere(matches)))
            .await;
        if inviting {
            return;
        }
        let Some(join) = joining else {
            return;
        };
        let groups = self.clone();
        (self.spawn)(Box::pin(async move {
            let confirm_req = match join.client_confirm {
                Some(client_confirm) => PeerRequest::PakeConfirm {
                    client_confirm,
                    matches,
                },
                None => PeerRequest::ConfirmJoin { matches },
            };
            // The inviting computer answers once its person has compared too.
            let answer = tokio::time::timeout(
                PICTURE_CHECK + REQUEST_TIMEOUT,
                groups.transport.request(&join.inviter, confirm_req),
            )
            .await;
            match answer {
                Ok(Ok(PeerResponse::Joined {
                    membership,
                    knowledge,
                })) if matches => {
                    groups
                        .emit(GroupEvent::Pairing(PairingStep::ConfirmedThere(true)))
                        .await;
                    groups
                        .finish_join(
                            join.group,
                            join.inviter,
                            membership,
                            knowledge,
                            join.computer_name,
                        )
                        .await;
                }
                _ if !matches => {}
                _ => {
                    groups
                        .emit(GroupEvent::Pairing(PairingStep::Failed(
                            PairingFailure::CodeMismatch,
                        )))
                        .await;
                    groups
                        .emit(GroupEvent::Problem(GroupProblem::Other(
                            "The computers weren't joined: the pictures didn't match, or the other person didn't answer in time.".into(),
                        )))
                        .await;
                }
            }
        }));
    }

    /// Inviting side: a nearby computer typed a code. One guess, then compare pictures.
    async fn code_join(
        &self,
        from: DeviceId,
        proof: [u8; 32],
        person: PersonId,
        computer_name: String,
        address: PeerAddress,
    ) -> PeerResponse {
        let me = self.me();
        let mut inner = self.inner.lock().await;
        let Some(roster) = inner.roster.clone() else {
            return PeerResponse::Refused {
                reason: Refusal::WrongGroup,
            };
        };
        let Some(mut short) = inner.short.take() else {
            return PeerResponse::Refused {
                reason: Refusal::InviteUnknown,
            };
        };
        // The code is spent by any attempt, right or wrong.
        self.transport.set_pairing_open(None);
        if !short.window.take_guess(now()) {
            return PeerResponse::Refused {
                reason: Refusal::InviteExpired,
            };
        }
        if invite_proof(&short.secret, &code_transcript(&me, &from)) != proof {
            drop(inner);
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "Someone typed a wrong code, so it stopped working. Show a new code to try again."
                    .into(),
            )))
            .await;
            return PeerResponse::Refused {
                reason: Refusal::InviteUnknown,
            };
        }
        let inviter_name = roster
            .owner_of(&me)
            .map(|member| member.name.clone())
            .unwrap_or_default();
        let person_name = match &short.kind {
            InviteKind::Person { name, .. } => name.clone(),
            InviteKind::OwnDevice => inviter_name.clone(),
        };
        let (answer, _) = tokio::sync::watch::channel(None);
        inner.pending_pair = Some(PendingPair {
            joiner: from,
            person,
            computer_name,
            address,
            kind: short.kind,
            answer,
        });
        drop(inner);
        let pictures = short_auth_string(&join_transcript(&me, &from, &roster.group), &me, &from);
        self.emit(GroupEvent::Pairing(PairingStep::PeerConnected))
            .await;
        self.emit(GroupEvent::Pairing(PairingStep::CodeReady(pictures)))
            .await;
        PeerResponse::CodeCheck {
            group: roster.group,
            group_name: roster.name,
            inviter_name,
            person_name,
        }
    }

    /// Inviting side: the joining person answered. Admit only if both said they match.
    async fn confirm_join(self: &Arc<Self>, from: DeviceId, matches: bool) -> PeerResponse {
        let refused = PeerResponse::Refused {
            reason: Refusal::InviteUnknown,
        };
        let mut answer = {
            let mut inner = self.inner.lock().await;
            match inner.pending_pair.as_ref() {
                Some(pending) if pending.joiner == from => {
                    if !matches {
                        inner.pending_pair = None;
                    }
                    pending_answer(inner.pending_pair.as_ref())
                }
                _ => return refused,
            }
        };
        self.emit(GroupEvent::Pairing(PairingStep::ConfirmedThere(matches)))
            .await;
        if !matches {
            return refused;
        }
        let here = match answer.as_mut() {
            Some(answer) => tokio::time::timeout(PICTURE_CHECK, answer.wait_for(Option::is_some))
                .await
                .ok()
                .and_then(Result::ok)
                .and_then(|value| *value),
            None => None,
        };
        let mut inner = self.inner.lock().await;
        let Some(pending) = inner
            .pending_pair
            .take()
            .filter(|pending| pending.joiner == from)
        else {
            return refused;
        };
        if here != Some(true) {
            return refused;
        }
        let group = inner.roster.as_ref().map(|roster| roster.group);
        let Some(group) = group else {
            return refused;
        };
        self.admit_kind(
            inner,
            Admission {
                from,
                group,
                kind: pending.kind,
                issuer: None,
                invite: None,
                person: pending.person,
                computer_name: pending.computer_name,
                address: pending.address,
            },
        )
        .await
    }

    /// Inviting side: handles `CPace` `PakeStart` for same-room 6-digit code pairing.
    async fn pake_start(
        &self,
        from: DeviceId,
        hint: u8,
        peer_share: Bytes,
        person: PersonId,
        computer_name: String,
        address: PeerAddress,
    ) -> PeerResponse {
        let client_arr: [u8; 32] = match peer_share.as_slice().try_into() {
            Ok(arr) => arr,
            Err(_) => {
                return PeerResponse::Refused {
                    reason: Refusal::Malformed,
                };
            }
        };
        let me = self.me();
        let mut inner = self.inner.lock().await;
        let Some(roster) = inner.roster.clone() else {
            return PeerResponse::Refused {
                reason: Refusal::WrongGroup,
            };
        };
        let (digits, kind) = {
            let Some(short) = inner.short.as_mut() else {
                return PeerResponse::Refused {
                    reason: Refusal::InviteUnknown,
                };
            };
            if !short.window.take_guess(now()) {
                inner.short.take();
                self.transport.set_pairing_open(None);
                return PeerResponse::Refused {
                    reason: Refusal::InviteExpired,
                };
            }
            (short.digits.clone(), short.kind.clone())
        };
        let Some(mut scalar) = random::<32>() else {
            return PeerResponse::Refused {
                reason: Refusal::Malformed,
            };
        };
        let context = code_transcript(&me, &from);
        let Some(server_share) = self.cipher.cpace_public_share(&digits, &context, &scalar) else {
            scalar.fill(0);
            return PeerResponse::Refused {
                reason: Refusal::Malformed,
            };
        };
        // Consume the short code only after generating our CPace share succeeds.
        inner.short.take();
        self.transport.set_pairing_open(None);
        let Some(shared_secret) = self
            .cipher
            .cpace_finish(&digits, &context, &scalar, &client_arr)
        else {
            scalar.fill(0);
            return PeerResponse::Refused {
                reason: Refusal::InviteUnknown,
            };
        };
        scalar.fill(0);
        let transcript = sovra_core::group::cpace_transcript(
            Some(&roster.group),
            hint,
            &me,
            &from,
            &server_share,
            &client_arr,
        );
        let server_confirm =
            sovra_core::group::cpace_confirm_mac(&shared_secret, "server", &transcript);
        let sas_key = sovra_core::group::cpace_sas_bytes(&shared_secret, &transcript);
        let inviter_name = roster
            .owner_of(&me)
            .map(|member| member.name.clone())
            .unwrap_or_default();
        let person_name = match &kind {
            InviteKind::Person { name, .. } => name.clone(),
            InviteKind::OwnDevice => inviter_name.clone(),
        };
        let (answer, _) = tokio::sync::watch::channel(None);
        inner.pending_pair = Some(PendingPair {
            joiner: from,
            person,
            computer_name: computer_name.clone(),
            address: address.clone(),
            kind,
            answer,
        });
        inner.pending_pake = Some(PendingPake {
            joiner: from,
            shared_secret,
            transcript,
        });
        drop(inner);
        let pictures = short_auth_string(&sas_key, &me, &from);
        self.emit(GroupEvent::Pairing(PairingStep::PeerConnected))
            .await;
        self.emit(GroupEvent::Pairing(PairingStep::CodeReady(pictures)))
            .await;
        PeerResponse::PakeChallenge {
            group: roster.group,
            group_name: roster.name,
            inviter_name,
            person_name,
            server_share: Bytes::from(server_share.to_vec()),
            server_confirm,
        }
    }

    /// Inviting side: verifies the joiner's `CPace` confirmation MAC before waiting for
    /// both people to confirm the matching emoji SAS.
    async fn pake_confirm(
        self: &Arc<Self>,
        from: DeviceId,
        client_confirm: [u8; 32],
        matches: bool,
    ) -> PeerResponse {
        let verified = {
            let mut inner = self.inner.lock().await;
            match inner.pending_pake.take().filter(|p| p.joiner == from) {
                Some(pake) => sovra_core::group::verify_cpace_confirm(
                    &pake.shared_secret,
                    "client",
                    &pake.transcript,
                    &client_confirm,
                ),
                None => false,
            }
        };
        if !verified {
            let mut inner = self.inner.lock().await;
            inner.pending_pair = None;
            return PeerResponse::Refused {
                reason: Refusal::InviteUnknown,
            };
        }
        self.confirm_join(from, matches).await
    }

    /// The whole group, or the two-person space with `with`.
    async fn space_with(&self, with: Option<PersonId>) -> Result<Space, GroupProblem> {
        let Some(other) = with else {
            return Ok(Space::Group);
        };
        let inner = self.inner.lock().await;
        // What is for one person never goes to everyone because that person is not known.
        let me = (inner.roster.as_ref())
            .filter(|roster| roster.people.contains_key(&other))
            .and_then(|roster| roster.owner_of(&self.me()))
            .map(|member| member.person);
        match me {
            Some(me) if me != other => Ok(Space::pair(me, other)),
            _ => Err(GroupProblem::Other(
                "That person isn't in this group, so nothing was sent.".into(),
            )),
        }
    }

    /// The people who have all of these shared details or artifacts. What is said about
    /// them goes to those people, so it is refused when that is not clear.
    async fn space_of(&self, ids: &[OpHash]) -> Result<Space, GroupProblem> {
        let inner = self.inner.lock().await;
        let mut spaces = ids.iter().map(|id| Self::space_holding(&inner, id));
        let first = spaces.next().flatten().ok_or_else(not_shared_here)?;
        spaces
            .all(|space| space == Some(first))
            .then_some(first)
            .ok_or_else(not_shared_here)
    }

    /// Where a new version of `original` goes, and the versions it replaces: to the people
    /// who have the original. `meant` is who the person was told would get it.
    async fn place_of_version(
        &self,
        original: &OpHash,
        meant: Option<Space>,
    ) -> Result<(Space, Vec<OpHash>), GroupProblem> {
        let inner = self.inner.lock().await;
        let space = Self::space_holding(&inner, original)
            .filter(|space| meant.is_none_or(|meant| meant == *space))
            .ok_or_else(not_shared_here)?;
        let before = Self::view_of(&inner, &space)
            .map(|view| view.latest_versions_of(original))
            .unwrap_or_default();
        Ok((space, before))
    }

    async fn create(self: &Arc<Self>, name: String, your_name: String, computer_name: String) {
        let mut inner = self.inner.lock().await;
        if inner.record.group.is_some() {
            drop(inner);
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "This computer is already in a group. Leave it first.".into(),
            )))
            .await;
            return;
        }
        let (Some(nonce), Some(person)) = (random::<16>(), random::<32>()) else {
            drop(inner);
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "This computer couldn't make a secure group key. Try again.".into(),
            )))
            .await;
            return;
        };
        let me = self.me();
        let group = GroupId::derive(&me, &nonce);
        let person = PersonId(person);
        let unsigned = UnsignedOp {
            group,
            author: me,
            seq: 1,
            prev: None,
            deps: Vec::new(),
            at: now(),
            body: MembershipBody::Genesis {
                name,
                nonce,
                founder: person,
                founder_name: your_name.clone(),
                device_name: computer_name.clone(),
            },
        };
        let op = unsigned
            .clone()
            .sign(self.transport.sign(&unsigned.signing_bytes()));
        let trial = fold(group, [&op], self.verifier.as_ref());
        if let Some(rejection) = trial.rejected.get(&op.hash()) {
            drop(inner);
            self.emit(GroupEvent::Problem(membership_problem(*rejection)))
                .await;
            return;
        }
        Self::start_switched_off(&mut inner);
        inner.record = GroupRecord {
            person: Some(person),
            person_name: your_name,
            computer_name,
            group: Some(group),
            membership: vec![op],
            knowledge: Vec::new(),
            addresses: Vec::new(),
            shown_at: Some(now()),
            // A new group starts with no invites out.
            invites: Vec::new(),
            // Everything off and nothing ticked, whatever an earlier group had.
            federated: sovra_core::group::FederatedSettings::default(),
            asks: Vec::new(),
            work: sovra_core::group::WorkSettings::default(),
            training_help: false,
            help_train: false,
            // History outlives any one group.
            audit: std::mem::take(&mut inner.record.audit),
            peer_audit: std::mem::take(&mut inner.record.peer_audit),
            audit_witnesses: std::mem::take(&mut inner.record.audit_witnesses),
            audit_forked: std::mem::take(&mut inner.record.audit_forked),
            // Keys belong to the group they were made for.
            lane_keys: std::collections::BTreeMap::new(),
        };
        inner.invites = InviteBook::default();
        inner.fleet.set_group(Some(group));
        self.refold(&mut inner).await;
        self.persist(&inner).await;
        drop(inner);
        self.knowledge
            .4
            .write()
            .expect("group registry lock is never poisoned")
            .insert(group, Arc::downgrade(self));
        self.publish_loaded().await;
    }

    async fn invite(self: &Arc<Self>, kind: InviteKind) {
        let mut inner = self.inner.lock().await;
        let me = self.me();
        let Some(roster) = inner.roster.clone() else {
            drop(inner);
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "Create or join a group first.".into(),
            )))
            .await;
            return;
        };
        if matches!(kind, InviteKind::Person { .. })
            && !roster
                .role_of(&me)
                .is_some_and(sovra_core::group::Role::manages)
        {
            drop(inner);
            self.emit(GroupEvent::Problem(GroupProblem::NotAllowed))
                .await;
            return;
        }
        if let InviteKind::Person { name, .. } = &kind
            && !sovra_core::group::valid_name(name)
        {
            // A link without a usable name could never let anyone in.
            drop(inner);
            self.emit(GroupEvent::Problem(GroupProblem::Other(format!(
                "Type their name first, so the group knows who joined. A name can be up to {} characters.",
                sovra_core::group::MAX_NAME_CHARS
            ))))
            .await;
            return;
        }
        let Some(secret) = random::<16>() else {
            drop(inner);
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "This computer couldn't make a secure invite. Try again.".into(),
            )))
            .await;
            return;
        };
        let at = now();
        inner.invites.prune(at);
        let invite = Invite::new(roster.group, kind, secret, at);
        inner.invites.issue(invite.clone());
        Self::keep_invites(&mut inner);
        self.persist(&inner).await;
        drop(inner);
        // The other admins hold it too, so it works while this computer is off.
        self.hand_over_invites().await;
        self.show_link(&roster, &invite).await;
        self.publish_invites().await;
    }

    /// The other admin computers, the ones heard from most recently first: they
    /// hold this computer's invites and can let a person in while it is off.
    fn backup_admins(&self, inner: &Inner) -> Vec<DeviceId> {
        let me = self.me();
        let Some(roster) = &inner.roster else {
            return Vec::new();
        };
        let mut admins: Vec<DeviceId> = roster
            .people
            .values()
            .filter(|member| member.role.manages())
            .flat_map(|member| member.devices.keys().copied())
            .filter(|device| sovra_core::group::may_hand_over_invites(roster, &me, device))
            .collect();
        admins.sort_by_key(|device| std::cmp::Reverse(inner.last_seen.get(device).copied()));
        admins
    }

    /// Tells every other admin computer about this computer's invites (and the
    /// other admins' invites it spent), each on its own owned task. A computer
    /// that is off hears it on a later catch-up.
    async fn hand_over_invites(self: &Arc<Self>) {
        let (group, handover, admins) = {
            let inner = self.inner.lock().await;
            let Some(group) = inner.record.group else {
                return;
            };
            let admins: Vec<PeerAddress> = self
                .backup_admins(&inner)
                .into_iter()
                .map(|device| Self::address_of(&inner.record, device))
                .collect();
            (group, inner.invites.handover(now()), admins)
        };
        if handover.mine.is_empty() && handover.used.is_empty() {
            return;
        }
        for admin in admins {
            let groups = self.clone();
            let request = PeerRequest::Invites {
                group,
                mine: handover.mine.clone(),
                used: handover.used.clone(),
            };
            (self.spawn)(Box::pin(async move {
                if let Err(error) = groups.ask(&admin, request).await {
                    tracing::debug!(%error, peer = %admin.device.fingerprint(), "invites not handed over yet");
                }
            }));
        }
    }

    /// Another admin computer's invites, held here so this computer can let the
    /// person in while that one is off. Only admins hand invites to admins.
    async fn take_invites(
        self: &Arc<Self>,
        from: DeviceId,
        mine: Vec<sovra_core::group::SavedInvite>,
        used: Vec<InviteId>,
    ) -> PeerResponse {
        let mut inner = self.inner.lock().await;
        let allowed = inner.roster.as_ref().and_then(|roster| {
            sovra_core::group::may_hand_over_invites(roster, &from, &self.me())
                .then_some(roster.group)
        });
        let Some(group) = allowed else {
            return PeerResponse::Refused {
                reason: Refusal::NotAMember,
            };
        };
        let handover = sovra_core::group::InviteHandover { mine, used };
        // Told only when it is behind, so two admins never answer each other for ever.
        let behind = inner.invites.is_behind(&handover);
        inner.invites.take_handover(from, &group, handover, now());
        Self::keep_invites(&mut inner);
        self.persist(&inner).await;
        // An admin that was off and is back hears at once which of its invites
        // were spent here meanwhile, instead of at the next catch-up.
        drop(inner);
        if behind {
            let groups = self.clone();
            (self.spawn)(Box::pin(async move { groups.hand_over_invites().await }));
        }
        self.publish_invites().await;
        PeerResponse::Accepted
    }

    async fn build_join_link(
        &self,
        roster: &GroupState,
        invite: &Invite,
    ) -> Result<String, String> {
        self.transport.wait_until_reachable(REACHABLE_WAIT_MS).await;
        let me = self.me();
        let mut address = self.transport.address();
        if address.relay.is_some() {
            // Prioritize private LAN IPv4 addresses over virtual/link-local/VPN
            // interfaces before trimming to 2 addresses for a compact link.
            address.addrs.sort_by_key(|text| addr_priority(text));
            address.addrs.retain(|text| addr_priority(text) < 5);
            address.addrs.truncate(2);
        }
        let backups = self.backup_admins(&*self.inner.lock().await);
        JoinLink::new(
            roster.group,
            roster.name.clone(),
            me,
            roster
                .owner_of(&me)
                .map(|member| member.name.clone())
                .unwrap_or_default(),
            invite.kind.clone(),
            invite.secret,
            invite.expires_at,
            address.relay,
            address.addrs,
        )
        .with_backups(backups)
        .encode_fitting()
        .map_err(|_| {
            "This invite link came out too long to use. Shorten the group's name or your own name, then try again.".to_owned()
        })
    }

    /// Shows an invite's link and QR code. The link is written afresh each time
    /// so it carries where this computer can be reached now, not where it was
    /// when the invite was made.
    async fn show_link(&self, roster: &GroupState, invite: &Invite) {
        let link = match self.build_join_link(roster, invite).await {
            Ok(link) => link,
            Err(message) => {
                self.emit(GroupEvent::Problem(GroupProblem::Other(message)))
                    .await;
                return;
            }
        };
        let qr = self
            .qr
            .as_ref()
            .map(|encode| encode(&link))
            .unwrap_or_default();
        self.emit(GroupEvent::InviteReady {
            link,
            expires_at: invite.expires_at,
            qr,
        })
        .await;
    }

    /// "Show the link again" for an invite that is still waiting.
    async fn show_invite(&self, id: InviteId) {
        let found = {
            let inner = self.inner.lock().await;
            inner
                .roster
                .clone()
                .zip(inner.invites.waiting(&id, now()).cloned())
        };
        if let Some((roster, invite)) = found {
            self.show_link(&roster, &invite).await;
        } else {
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "That invite isn't waiting any more. Make a new one.".into(),
            )))
            .await;
            self.publish_invites().await;
        }
    }

    /// Stops a waiting invite's link from working, here and after a restart.
    async fn cancel_invite(self: &Arc<Self>, id: InviteId) {
        {
            let mut inner = self.inner.lock().await;
            if inner.invites.cancel(&id) {
                Self::keep_invites(&mut inner);
                self.persist(&inner).await;
            }
        }
        // The admins holding it stop accepting it too.
        self.hand_over_invites().await;
        self.publish_invites().await;
    }

    /// Takes the history a group handed this computer and becomes a member.
    async fn finish_join(
        self: &Arc<Self>,
        group: GroupId,
        inviter: PeerAddress,
        membership: Vec<MembershipOp>,
        knowledge: Vec<KnowledgeOp>,
        computer_name: String,
    ) {
        let me = self.me();
        let mut inner = self.inner.lock().await;
        // Also covers a record an older Sovra left with the switches of another group.
        Self::start_switched_off(&mut inner);
        inner.record.group = Some(group);
        inner.record.membership = membership;
        inner.record.knowledge = knowledge;
        inner.fleet.set_group(Some(group));
        Self::remember(&mut inner.record, inviter);
        self.refold(&mut inner).await;
        let member = inner
            .roster
            .as_ref()
            .and_then(|roster| roster.owner_of(&me))
            .map(|member| (member.person, member.name.clone()));
        let Some((person, name)) = member else {
            Self::forget_group(&mut inner);
            inner.fleet.set_group(None);
            self.refold(&mut inner).await;
            drop(inner);
            self.emit(GroupEvent::Pairing(PairingStep::Failed(
                PairingFailure::Refused,
            )))
            .await;
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "The other computer didn't add this one. Ask for a new invite.".into(),
            )))
            .await;
            return;
        };
        inner.record.person = Some(person);
        inner.record.person_name = name;
        inner.record.computer_name = computer_name;
        self.persist(&inner).await;
        drop(inner);
        self.knowledge
            .4
            .write()
            .expect("group registry lock is never poisoned")
            .insert(group, Arc::downgrade(self));
        self.emit(GroupEvent::Pairing(PairingStep::SkipCode)).await;
        self.emit(GroupEvent::Pairing(PairingStep::Admitted { group }))
            .await;
        self.publish_loaded().await;
    }

    /// Whether join number `run` is still the one this computer is on.
    async fn still_joining(&self, run: u64) -> bool {
        self.inner.lock().await.join_run == run
    }

    /// Returns once join number `run` was stopped or replaced.
    async fn join_stopped(&self, run: u64) {
        while self.still_joining(run).await {
            tokio::time::sleep(JOIN_STOP_POLL).await;
        }
    }

    async fn say_waiting(&self, link: &JoinLink, tries: u32) {
        self.emit(GroupEvent::JoinWaiting(Some(JoinWaiting {
            group_name: link.group_name.clone(),
            inviter_name: link.inviter_name.clone(),
            tries,
            backups: link.backups.len(),
        })))
        .await;
    }

    /// While the inviting computer does not answer: asks each other admin
    /// computer the link names to let this one in. Returns the first that did,
    /// with its answer, or the first final refusal. An admin that does not hold
    /// the invite yet, or that sees the inviter online, is skipped: this
    /// computer keeps trying.
    async fn join_through_backups(
        &self,
        link: &JoinLink,
        person: PersonId,
        person_name: &str,
        computer_name: &str,
        run: u64,
    ) -> Option<(PeerAddress, PeerResponse)> {
        let me = self.me();
        for backup in &link.backups {
            if !self.still_joining(run).await {
                return None;
            }
            let address = PeerAddress {
                device: *backup,
                relay: None,
                addrs: Vec::new(),
            };
            let request = PeerRequest::Join {
                group: link.group,
                proof: invite_proof(&link.secret, &join_transcript(backup, &me, &link.group)),
                person,
                person_name: person_name.to_owned(),
                computer_name: computer_name.to_owned(),
                from: self.transport.address(),
            };
            match self.ask(&address, request).await {
                Ok(answer @ PeerResponse::Joined { .. }) => return Some((address, answer)),
                Ok(PeerResponse::Refused {
                    reason: reason @ (Refusal::InviteUsed | Refusal::InviteExpired),
                }) => {
                    return Some((address, PeerResponse::Refused { reason }));
                }
                Ok(other) => {
                    tracing::debug!(?other, backup = %backup.fingerprint(), "another admin couldn't let this computer in yet");
                }
                Err(error) => {
                    tracing::debug!(%error, backup = %backup.fingerprint(), "another admin isn't answering either");
                }
            }
        }
        None
    }

    async fn join(self: &Arc<Self>, link: &str, computer_name: String, run: u64) {
        let link = match JoinLink::parse(link, now()) {
            Ok(link) => link,
            Err(error) => {
                let problem = match error {
                    LinkError::Expired => GroupProblem::InviteExpired,
                    LinkError::NotALink | LinkError::TooLong | LinkError::Damaged => {
                        GroupProblem::BadInvite
                    }
                    LinkError::NewerVersion => GroupProblem::Other(error.to_string()),
                };
                self.emit(GroupEvent::Problem(problem)).await;
                return;
            }
        };
        if self.inner.lock().await.record.group.is_some() {
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "This computer is already in a group. Leave it first.".into(),
            )))
            .await;
            return;
        }
        if !sovra_core::group::valid_name(&computer_name) {
            self.emit(GroupEvent::Problem(unnamed_computer())).await;
            return;
        }
        let me = self.me();
        // Deterministic per (group, invite_secret, device) so retries never create ghost members.
        let person = joiner_person_id(&link.group, &link.secret, &me);
        let person_name = match &link.kind {
            InviteKind::Person { name, .. } => name.clone(),
            InviteKind::OwnDevice => link.inviter_name.clone(),
        };
        let inviter = PeerAddress {
            device: link.inviter,
            relay: link.relay.clone(),
            addrs: link.addrs.clone(),
        };
        self.emit(GroupEvent::Pairing(PairingStep::PeerConnected))
            .await;
        // The inviting computer learns where to find this one from the request.
        self.transport.wait_until_reachable(REACHABLE_WAIT_MS).await;
        let mut tries: u32 = 0;
        loop {
            if !self.still_joining(run).await {
                // Cancelled (the screen already heard) or replaced by a newer join.
                return;
            }
            if now() >= link.expires_at {
                self.emit(GroupEvent::Pairing(PairingStep::Failed(
                    PairingFailure::Expired,
                )))
                .await;
                self.emit(GroupEvent::Problem(GroupProblem::InviteExpired))
                    .await;
                return;
            }
            let request = PeerRequest::Join {
                group: link.group,
                proof: invite_proof(
                    &link.secret,
                    &join_transcript(&link.inviter, &me, &link.group),
                ),
                person,
                person_name: person_name.clone(),
                computer_name: computer_name.clone(),
                from: self.transport.address(),
            };
            // One request, watched three ways: its answer, the moment it has
            // taken long enough to say so, and the person pressing Stop.
            let answer = {
                let ask = self.ask_within(&inviter, request, SYNC_TIMEOUT);
                let stopped = self.join_stopped(run);
                tokio::pin!(ask, stopped);
                let early = tokio::select! {
                    answer = &mut ask => Some(answer),
                    () = &mut stopped => return,
                    () = tokio::time::sleep(JOIN_PATIENCE) => None,
                };
                if let Some(answer) = early {
                    answer
                } else {
                    self.say_waiting(&link, tries.saturating_add(1)).await;
                    tokio::select! {
                        answer = &mut ask => answer,
                        () = &mut stopped => return,
                    }
                }
            };
            // The inviting computer is off: any other admin holding the invite
            // can let this one in instead.
            let (admitted_by, answer) = match answer {
                Err(error) if !link.backups.is_empty() => {
                    match self
                        .join_through_backups(&link, person, &person_name, &computer_name, run)
                        .await
                    {
                        Some((backup, answer)) => (backup, Ok(answer)),
                        None => (inviter.clone(), Err(error)),
                    }
                }
                answer => (inviter.clone(), answer),
            };
            match answer {
                Ok(PeerResponse::Joined {
                    membership,
                    knowledge,
                }) => {
                    self.finish_join(
                        link.group,
                        admitted_by,
                        membership,
                        knowledge,
                        computer_name,
                    )
                    .await;
                    return;
                }
                Ok(PeerResponse::Refused { reason }) => {
                    self.emit(GroupEvent::Pairing(PairingStep::Failed(
                        PairingFailure::Refused,
                    )))
                    .await;
                    // "Not a member" here means the inviting computer could
                    // not add this one, not that anyone lacks permission.
                    let problem = match reason {
                        Refusal::NotAMember => GroupProblem::Other(
                            "Their computer couldn't add this one. Ask them for a new invite."
                                .into(),
                        ),
                        reason => refusal_problem(reason),
                    };
                    self.emit(GroupEvent::Problem(problem)).await;
                    return;
                }
                Ok(other) => {
                    tracing::debug!(?other, "unexpected join answer");
                    self.emit(GroupEvent::Pairing(PairingStep::Failed(
                        PairingFailure::Refused,
                    )))
                    .await;
                    self.emit(GroupEvent::Problem(GroupProblem::BadInvite))
                        .await;
                    return;
                }
                Err(error) => {
                    // Not there yet: switched off, asleep, or still starting. The
                    // link stays good for days, so keep trying until it answers.
                    tracing::info!(%error, tries, "join request not delivered; trying again");
                    if !self.still_joining(run).await {
                        return;
                    }
                    let wait = JOIN_RETRY_WAITS[usize::try_from(tries)
                        .map_or(JOIN_RETRY_WAITS.len() - 1, |index| {
                            index.min(JOIN_RETRY_WAITS.len() - 1)
                        })];
                    tries = tries.saturating_add(1);
                    self.say_waiting(&link, tries).await;
                    tokio::select! {
                        () = tokio::time::sleep(wait) => {}
                        () = self.join_stopped(run) => return,
                    }
                }
            }
        }
    }

    /// Signs a membership change, keeps it only if the rules accept it, and sends it.
    async fn membership(self: &Arc<Self>, body: MembershipBody) {
        let mut inner = self.inner.lock().await;
        let Some(roster) = inner.roster.clone() else {
            drop(inner);
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "Create or join a group first.".into(),
            )))
            .await;
            return;
        };
        let unsigned = roster.draft(self.me(), now(), body);
        let op = unsigned
            .clone()
            .sign(self.transport.sign(&unsigned.signing_bytes()));
        // Tried on top of the history where it lies: nothing is copied for it.
        let trial = fold(
            roster.group,
            inner.record.membership.iter().chain(std::iter::once(&op)),
            self.verifier.as_ref(),
        );
        if !trial.applied.contains(&op.hash()) {
            let rejection = trial
                .rejected
                .get(&op.hash())
                .copied()
                .unwrap_or(Rejection::NotAllowed);
            drop(inner);
            self.emit(GroupEvent::Problem(membership_problem(rejection)))
                .await;
            return;
        }
        let peers = self.peers(&inner);
        let grant_targets: Vec<DeviceId> = match &op.unsigned.body {
            MembershipBody::SetDepartment { members, .. } => inner
                .roster
                .as_ref()
                .map(|before| {
                    members
                        .iter()
                        .filter_map(|p| before.people.get(p))
                        .flat_map(|m| m.devices.keys().copied())
                        .collect()
                })
                .unwrap_or_default(),
            MembershipBody::ChangeRole { person, role } if role.reads() => inner
                .roster
                .as_ref()
                .and_then(|before| before.people.get(person))
                .filter(|m| !m.role.reads())
                .map(|m| m.devices.keys().copied().collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        inner.record.membership.push(op.clone());
        self.refold(&mut inner).await;
        // Grant historical lane keys to members who just joined a circle or were
        // promoted from Contributor to a reading role so existing history opens immediately.
        let mut granted = Vec::new();
        if !grant_targets.is_empty()
            && let Some(roster_after) = inner.roster.clone()
        {
            let target_set: BTreeSet<DeviceId> = grant_targets.into_iter().collect();
            let views: Vec<(Space, OpHash, [u8; 32], Vec<DeviceId>)> = std::iter::once(&inner.view)
                .chain(inner.pairs.values())
                .flat_map(|view| {
                    view.keys.iter().filter_map(|(id, lane_key)| {
                        let key = inner.lane_keys.get(id).copied()?;
                        let missing: Vec<DeviceId> = target_set
                            .iter()
                            .copied()
                            .filter(|device| {
                                view.space.reaches(&roster_after, device)
                                    && !lane_key.grants.contains_key(device)
                            })
                            .collect();
                        (!missing.is_empty()).then_some((view.space, *id, key, missing))
                    })
                })
                .collect();
            let mut granted_spaces = BTreeSet::new();
            for (space, id, key, missing) in views {
                if granted_spaces.contains(&space) {
                    self.refold(&mut inner).await;
                }
                if let Some(grant_op) =
                    self.sign_next(&inner, &space, self.grant_body(id, &key, &missing))
                {
                    inner.record.knowledge.push(grant_op.clone());
                    inner.dirty_lanes.insert(grant_op.unsigned().lane);
                    granted_spaces.insert(space);
                    granted.push(grant_op);
                }
            }
            if !granted.is_empty() {
                self.refold(&mut inner).await;
            }
        }
        let left = inner
            .roster
            .as_ref()
            .is_some_and(|roster| !roster.admits(&self.me()));
        if left {
            Self::forget_group(&mut inner);
            self.refold(&mut inner).await;
        }
        let snapshot = Self::snapshot_record(&mut inner);
        let roster_now = inner.roster.clone();
        let shared = Self::shared(&inner);
        let parcels = Self::pack(&mut inner, peers, &[]);
        drop(inner);
        let _ = self.persist_snapshot(snapshot).await;
        self.broadcast(roster.group, &[op], parcels);
        if left {
            self.publish_left().await;
        } else {
            self.publish_changed(roster_now, shared).await;
            self.resync_wanted
                .store(true, std::sync::atomic::Ordering::SeqCst);
            self.resync.notify_one();
        }
    }

    /// As `knowledge`, for a place that may have been refused.
    async fn knowledge_in(
        self: &Arc<Self>,
        space: Result<Space, GroupProblem>,
        body: KnowledgeBody,
    ) {
        match space {
            Ok(space) => self.knowledge(space, body).await,
            Err(problem) => self.emit(GroupEvent::Problem(problem)).await,
        }
    }

    /// Signs a knowledge change, keeps it only if the rules accept it, and sends it.
    async fn knowledge(self: &Arc<Self>, space: Space, body: KnowledgeBody) {
        if let Err(problem) = self.save_knowledge(space, body, None).await {
            self.emit(GroupEvent::Problem(problem)).await;
        }
    }

    async fn publish_project(
        self: &Arc<Self>,
        publication: &ProjectPublication,
    ) -> Result<(), GroupProblem> {
        let body = match &publication.text {
            Some(content) => KnowledgeBody::ShareArtifact {
                title: publication.title.clone(),
                kind: sovra_core::artifacts::ArtifactKind::Document,
                language: SHARED_PROJECT.into(),
                content: content.as_str().into(),
                replaces: publication.previous.into_iter().collect(),
                origin: publication.id.clone(),
            },
            None => KnowledgeBody::Withdraw {
                detail: publication
                    .previous
                    .ok_or_else(|| GroupProblem::Other("Choose a shared project first.".into()))?,
            },
        };
        self.save_knowledge(publication.space, body, Some(publication))
            .await
    }

    async fn report_share_problem(
        &self,
        request_id: Option<ShareRequestId>,
        problem: GroupProblem,
    ) {
        if let Some(request_id) = request_id {
            let group = self.group().await;
            self.tell(GroupEvent::ShareFailed {
                request_id,
                group,
                problem,
            })
            .await;
        } else {
            self.emit(GroupEvent::Problem(problem)).await;
        }
    }

    /// Publishes a batch of live collaborative project sync operations in `space`
    /// with a single persist, refold, and broadcast. All of them are kept, or none.
    pub(super) async fn publish_live_project_ops(
        self: &Arc<Self>,
        space: Space,
        ops: Vec<sovra_core::group::ProjectSyncBody>,
        request_id: Option<ShareRequestId>,
    ) -> Result<(), GroupProblem> {
        for change in &ops {
            change.validate().map_err(|error| {
                GroupProblem::Other(format!("That project update can't be shared: {error}."))
            })?;
        }
        let mut inner = self.inner.lock().await;
        let Some(roster) = inner.roster.clone() else {
            return Err(GroupProblem::Other("Create or join a group first.".into()));
        };
        live_projects::may_add(&roster, &self.me(), &space)?;
        if Self::view_of(&inner, &space).is_none() {
            return Err(GroupProblem::Other(
                "That person isn't in your group.".into(),
            ));
        }
        if ops.is_empty() {
            // Only the choice of what to share changed: there is nothing to send.
            drop(inner);
            if request_id.is_some() {
                self.tell(GroupEvent::Shared {
                    group: roster.group,
                    group_name: roster.name.clone(),
                    request_id,
                })
                .await;
            }
            return Ok(());
        }
        let saved_knowledge_len = inner.record.knowledge.len();
        let saved_audit_len = inner.record.audit.len();
        let saved_audit = inner.audit.clone();
        let saved_keys: BTreeSet<_> = inner.lane_keys.keys().copied().collect();
        let lane = space.lane(&roster.group);
        let Some((key_id, key, mut new_ops)) = self.ensure_key(&mut inner, &roster, &space).await
        else {
            return Err(GroupProblem::Other(
                "This computer couldn't make a secure key for the group. Try again.".into(),
            ));
        };
        let me = self.me();
        let membership_heads = roster.heads.clone();
        let (mut seq, mut prev, mut deps) = {
            let Some(view) = Self::view_of(&inner, &space) else {
                return Err(GroupProblem::Other(
                    "That person isn't in your group.".into(),
                ));
            };
            let (seq, prev) = match view.author_tip(&me) {
                Some((seq, hash)) => (seq + 1, Some(hash)),
                None => (1, None),
            };
            let deps: Vec<OpHash> = view
                .heads
                .iter()
                .copied()
                .filter(|head| Some(*head) != prev)
                .collect();
            (seq, prev, deps)
        };
        let mut added_audit = false;
        let mut last_hash = None;
        let mut made = Vec::new();
        for change in ops {
            let project_uid = change.project_uid().to_owned();
            let body = KnowledgeBody::ProjectOp {
                project_uid,
                change,
            };
            let audited = audit::shared_item(&body);
            let Some(ciphertext) = serde_json::to_vec(&body).ok().and_then(|plaintext| {
                let aad = sealed_aad(&roster.group, &lane, &key_id, &me);
                self.cipher.encrypt(&key, &aad, &plaintext)
            }) else {
                let unsaved = inner.record.knowledge.split_off(saved_knowledge_len);
                for op in unsaved {
                    inner.opened.remove(&op.hash());
                }
                inner.lane_keys.retain(|id, _| saved_keys.contains(id));
                inner.record.audit.truncate(saved_audit_len);
                inner.audit = saved_audit;
                return Err(GroupProblem::Other(
                    "This computer couldn't seal that for the group. Try again.".into(),
                ));
            };
            let payload_hash = ContentHash::of(&ciphertext);
            let unsigned = sovra_core::group::UnsignedKnowledge {
                group: roster.group,
                lane,
                author: me,
                seq,
                prev,
                deps: std::mem::take(&mut deps),
                at: now(),
                membership_heads: membership_heads.clone(),
                payload_hash: Some(payload_hash),
                body: KnowledgeBody::Sealed {
                    key: key_id,
                    ciphertext: Bytes::from(ciphertext),
                },
            };
            let op = unsigned
                .clone()
                .sign(self.transport.sign(&unsigned.signing_bytes()));
            let op_hash = op.hash();
            made.push(op_hash);
            inner.opened.insert(op_hash, body);
            inner.record.knowledge.push(op.clone());
            new_ops.push(op);
            seq = seq.saturating_add(1);
            prev = Some(op_hash);
            last_hash = Some(op_hash);
            if let Some((item, kind)) = audited {
                self.record_audit(
                    &mut inner,
                    AuditEvent::Stored {
                        item,
                        kind,
                        department: audit::lane_department(&lane),
                        device: me,
                    },
                );
                added_audit = true;
            }
        }
        inner.dirty_lanes.insert(lane);
        let peers = self.peers(&inner);
        let parcels = Self::pack(&mut inner, peers, &new_ops);
        let lane_count = inner
            .record
            .knowledge
            .iter()
            .filter(|entry| entry.unsigned().lane == lane)
            .count() as u64;
        self.refold(&mut inner).await;
        // What the group's own rules refuse here, every other computer refuses too.
        let refused = Self::view_of(&inner, &space).and_then(|view| {
            made.iter()
                .find_map(|hash| view.rejected.get(hash).copied())
        });
        if let Some(refused) = refused {
            let unsaved = inner.record.knowledge.split_off(saved_knowledge_len);
            for op in unsaved {
                inner.opened.remove(&op.hash());
            }
            inner.lane_keys.retain(|id, _| saved_keys.contains(id));
            inner.record.audit.truncate(saved_audit_len);
            inner.audit = saved_audit;
            inner.dirty_lanes.insert(lane);
            self.refold(&mut inner).await;
            return Err(knowledge_problem(refused));
        }
        let snapshot = Self::snapshot_record(&mut inner);
        let roster_now = inner.roster.clone();
        let shared = Self::shared(&inner);
        drop(inner);
        if let Err(error) = self.persist_snapshot(snapshot).await {
            let mut inner = self.inner.lock().await;
            let unsaved = inner.record.knowledge.split_off(saved_knowledge_len);
            for op in unsaved {
                inner.opened.remove(&op.hash());
            }
            inner.lane_keys.retain(|id, _| saved_keys.contains(id));
            inner.record.audit.truncate(saved_audit_len);
            inner.audit = saved_audit;
            inner.dirty_lanes.insert(lane);
            self.refold(&mut inner).await;
            return Err(GroupProblem::Other(format!(
                "Nothing was shared because this computer couldn't save it: {error}. Try again."
            )));
        }
        if !new_ops.is_empty() {
            self.broadcast(roster.group, &[], parcels);
            self.announce_heads(roster.group, lane, lane_count, last_hash)
                .await;
        }
        // A change that follows by itself answers nobody: a page that waits for its own
        // share must not take this for it.
        if request_id.is_some() {
            self.tell(GroupEvent::Shared {
                group: roster.group,
                group_name: roster.name.clone(),
                request_id,
            })
            .await;
        }
        self.publish_changed(roster_now, shared).await;
        if added_audit {
            self.publish_audit().await;
        }
        Ok(())
    }

    async fn save_knowledge(
        self: &Arc<Self>,
        space: Space,
        body: KnowledgeBody,
        project: Option<&ProjectPublication>,
    ) -> Result<(), GroupProblem> {
        self.save_knowledge_with_key(space, body, project, None, None)
            .await
    }

    async fn save_knowledge_with_key(
        self: &Arc<Self>,
        space: Space,
        body: KnowledgeBody,
        project: Option<&ProjectPublication>,
        request_id: Option<ShareRequestId>,
        preset_key: Option<(OpHash, [u8; 32])>,
    ) -> Result<(), GroupProblem> {
        self.save_knowledge_returning_id(space, body, project, request_id, preset_key)
            .await
            .map(|_| ())
    }

    async fn save_knowledge_returning_id(
        self: &Arc<Self>,
        space: Space,
        body: KnowledgeBody,
        project: Option<&ProjectPublication>,
        request_id: Option<ShareRequestId>,
        preset_key: Option<(OpHash, [u8; 32])>,
    ) -> Result<OpHash, GroupProblem> {
        let sharing = matches!(
            body,
            KnowledgeBody::Share { .. }
                | KnowledgeBody::ShareArtifact { .. }
                | KnowledgeBody::ShareTemplate { .. }
                | KnowledgeBody::ShareFile { .. }
                | KnowledgeBody::ProjectOp { .. }
        );
        let redact_target = match &body {
            KnowledgeBody::Redact { detail } => Some(*detail),
            _ => None,
        };
        let checked = match &body {
            KnowledgeBody::Share { text, about, .. } => {
                check_share(text, about).map_err(|error| error.to_string())
            }
            KnowledgeBody::ShareArtifact {
                title,
                language,
                content,
                ..
            } => check_artifact(title, language, content)
                .map_err(|error| format!("That can't be shared: {error}.")),
            KnowledgeBody::ShareTemplate { template, .. } => {
                check_template(template).map_err(|error| format!("That can't be shared: {error}."))
            }
            KnowledgeBody::ShareFile {
                manifest, caption, ..
            } => check_file_manifest(manifest, caption)
                .map_err(|error| format!("That file can't be shared: {error}.")),
            KnowledgeBody::ProjectOp {
                project_uid,
                change,
            } => {
                if project_uid == change.project_uid() {
                    change
                        .validate()
                        .map_err(|error| format!("That project update can't be shared: {error}."))
                } else {
                    Err("Project update id mismatch.".into())
                }
            }
            KnowledgeBody::Corroborate { .. }
            | KnowledgeBody::Withdraw { .. }
            | KnowledgeBody::Redact { .. } => Ok(()),
            // Built here, never asked for by the UI.
            KnowledgeBody::KeyGrant { .. }
            | KnowledgeBody::Sealed { .. }
            | KnowledgeBody::Detached { .. } => Err("That can't be shared directly.".into()),
        };
        checked.map_err(GroupProblem::Other)?;
        let mut inner = self.inner.lock().await;
        let Some(roster) = inner.roster.clone() else {
            return Err(GroupProblem::Other("Create or join a group first.".into()));
        };
        if let Some(publication) = project {
            publication.validate(
                &roster,
                &self.me(),
                std::iter::once(&inner.view)
                    .chain(inner.pairs.values())
                    .flat_map(|view| view.artifacts.values()),
            )?;
        }
        if Self::view_of(&inner, &space).is_none() {
            return Err(GroupProblem::Other(
                "That person isn't in your group.".into(),
            ));
        }
        // A failed write must not escape through later syncs or helper recall.
        let saved_knowledge_len = inner.record.knowledge.len();
        let saved_audit_len = inner.record.audit.len();
        let saved_audit = inner.audit.clone();
        let saved_keys: BTreeSet<_> = inner.lane_keys.keys().copied().collect();
        let lane = space.lane(&roster.group);
        let (key_id, key, mut new_ops) = if let Some((id, bytes)) = preset_key {
            (id, bytes, Vec::new())
        } else {
            let Some(ensured) = self.ensure_key(&mut inner, &roster, &space).await else {
                return Err(GroupProblem::Other(
                    "This computer couldn't make a secure key for the group. Try again.".into(),
                ));
            };
            ensured
        };
        let me = self.me();
        let audited = audit::shared_item(&body);
        let ciphertext = serde_json::to_vec(&body).ok().and_then(|plaintext| {
            let aad = sealed_aad(&roster.group, &lane, &key_id, &me);
            self.cipher.encrypt(&key, &aad, &plaintext)
        });
        let payload_hash = ciphertext.as_deref().map(ContentHash::of);
        let membership_heads = roster.heads.clone();
        let op = ciphertext.and_then(|ciphertext| {
            let mut unsigned = Self::view_of(&inner, &space)?.draft(
                me,
                now(),
                KnowledgeBody::Sealed {
                    key: key_id,
                    ciphertext: Bytes::from(ciphertext),
                },
            )?;
            unsigned.membership_heads = membership_heads;
            unsigned.payload_hash = payload_hash;
            Some(
                unsigned
                    .clone()
                    .sign(self.transport.sign(&unsigned.signing_bytes())),
            )
        });
        let rejection = match &op {
            Some(op) => {
                inner.opened.insert(op.hash(), body);
                let trial = fold_space_with_membership(
                    &roster,
                    &inner.record.membership,
                    space,
                    inner.record.knowledge.iter().chain(std::iter::once(op)),
                    self.verifier.as_ref(),
                    &inner.opened,
                );
                trial.rejected.get(&op.hash()).copied()
            }
            None => None,
        };
        let problem = match (&op, rejection) {
            (None, _) => Some(GroupProblem::Other(
                "This computer couldn't seal that for the group. Try again.".into(),
            )),
            (Some(op), Some(rejection)) => {
                inner.opened.remove(&op.hash());
                Some(knowledge_problem(rejection))
            }
            (Some(op), None) => {
                inner.record.knowledge.push(op.clone());
                inner.dirty_lanes.insert(lane);
                new_ops.push(op.clone());
                if let Some((item, kind)) = audited {
                    self.record_audit(
                        &mut inner,
                        AuditEvent::Stored {
                            item,
                            kind,
                            department: audit::lane_department(&lane),
                            device: me,
                        },
                    );
                }
                if let Some(target) = redact_target {
                    self.record_audit(
                        &mut inner,
                        AuditEvent::Purged {
                            item: ContentHash(target.0),
                            department: audit::lane_department(&lane),
                            device: me,
                        },
                    );
                }
                None
            }
        };
        let audit_changed = problem.is_none() && (audited.is_some() || redact_target.is_some());
        if let Err(error) = self.save_record(&inner.record).await {
            tracing::warn!(%error, "group share not saved");
            let unsaved = inner.record.knowledge.split_off(saved_knowledge_len);
            for op in unsaved {
                inner.opened.remove(&op.hash());
            }
            inner.lane_keys.retain(|id, _| saved_keys.contains(id));
            inner.record.audit.truncate(saved_audit_len);
            inner.audit = saved_audit;
            self.refold(&mut inner).await;
            return Err(GroupProblem::Other(format!(
                "Nothing was shared because this computer couldn't save it: {error}. Try again."
            )));
        }
        self.refold(&mut inner).await;
        if problem.is_none()
            && let Some(target) = redact_target
        {
            self.purge_redacted_blobs(&inner, &[target]).await;
        }
        let op_hash = op.as_ref().map(KnowledgeOp::hash);
        let lane_count = inner
            .record
            .knowledge
            .iter()
            .filter(|entry| entry.unsigned().lane == lane)
            .count() as u64;
        let roster_now = inner.roster.clone();
        let shared = Self::shared(&inner);
        // Key grants made on the way go out even when the share itself was refused.
        let peers = self.peers(&inner);
        let parcels = Self::pack(&mut inner, peers, &new_ops);
        drop(inner);
        if !new_ops.is_empty() {
            self.broadcast(roster.group, &[], parcels);
            self.announce_heads(roster.group, lane, lane_count, op_hash)
                .await;
        }
        if sharing && problem.is_none() && project.is_none() {
            self.tell(GroupEvent::Shared {
                group: roster.group,
                group_name: roster.name.clone(),
                request_id,
            })
            .await;
        }
        self.publish_changed(roster_now, shared).await;
        if audit_changed {
            self.publish_audit().await;
        }
        match (problem, op_hash) {
            (Some(err), _) => Err(err),
            (None, Some(hash)) => Ok(hash),
            (None, None) => Err(GroupProblem::Other("Nothing was saved.".into())),
        }
    }

    /// Admits a computer holding a live invite: signs its addition and hands it the history.
    async fn admit(
        self: &Arc<Self>,
        from: DeviceId,
        group: GroupId,
        proof: [u8; 32],
        person: PersonId,
        computer_name: String,
        address: PeerAddress,
    ) -> PeerResponse {
        if !sovra_core::group::valid_name(&computer_name) {
            // Refused before the invite is looked at, so the link stays good.
            return PeerResponse::Refused {
                reason: Refusal::Malformed,
            };
        }
        let mut inner = self.inner.lock().await;
        let me = self.me();
        let at = now();
        let last_seen = inner.last_seen.clone();
        let away = inner.away.clone();
        // Another admin's invite is used here only while that admin's computer
        // is away; while it is online it answers itself. "Away" is the exact
        // order of the last answer and the last miss (`Inner::away`), never a
        // comparison of two clock readings; the clock only judges long silence.
        let redeemed =
            inner
                .invites
                .redeem_any(&proof, &join_transcript(&me, &from, &group), at, |issuer| {
                    away.contains(issuer)
                        || sovra_core::group::backup_may_admit(
                            last_seen.get(issuer).copied(),
                            None,
                            at,
                        )
                });
        let already_in = inner
            .roster
            .as_ref()
            .is_some_and(|roster| roster.admits(&from));
        let (invite, issuer) = match redeemed {
            Ok(redeemed) if already_in => {
                // A computer already in the group needs no second invite: the
                // link stays good for whoever it was really meant for.
                inner.invites.reopen(&InviteId::of(&redeemed.invite));
                Self::keep_invites(&mut inner);
                return Self::joined_again(&inner, &from);
            }
            Ok(redeemed) => (redeemed.invite, redeemed.issuer),
            // The proof is bound to this joiner and this computer, so the same
            // computer is asking again: its first answer was lost on the way.
            // Give it the same answer instead of "invite used" for ever.
            Err(RedeemError::AlreadyUsed) if already_in => {
                return Self::joined_again(&inner, &from);
            }
            Err(error) => {
                return PeerResponse::Refused {
                    reason: match error {
                        RedeemError::Unknown | RedeemError::InviterOnline => Refusal::InviteUnknown,
                        RedeemError::Expired => Refusal::InviteExpired,
                        RedeemError::AlreadyUsed => Refusal::InviteUsed,
                    },
                };
            }
        };
        // The invite is spent: keep that across a restart too.
        Self::keep_invites(&mut inner);
        let id = InviteId::of(&invite);
        let response = self
            .admit_kind(
                inner,
                Admission {
                    from,
                    group,
                    kind: invite.kind,
                    issuer,
                    invite: Some(id),
                    person,
                    computer_name,
                    address,
                },
            )
            .await;
        if matches!(response, PeerResponse::Refused { .. }) {
            // Nobody arrived, so the link is not spent.
            let mut inner = self.inner.lock().await;
            inner.invites.reopen(&id);
            Self::keep_invites(&mut inner);
            self.persist(&inner).await;
        } else {
            // Every admin holding this invite stops accepting it.
            self.hand_over_invites().await;
        }
        self.publish_invites().await;
        response
    }

    /// The answer to a join from a computer that is already in the group: the
    /// same membership and history a first answer carries, changing nothing.
    /// `KeyGrant` operations are placed first so the joiner decrypts immediately.
    fn joined_again(inner: &Inner, from: &DeviceId) -> PeerResponse {
        let visible = match &inner.roster {
            Some(roster) => Self::reachable(roster, inner.record.knowledge.clone(), from),
            None => Vec::new(),
        };
        let (mut grants, rest): (Vec<_>, Vec<_>) = visible
            .into_iter()
            .partition(|op| matches!(&op.unsigned().body, KnowledgeBody::KeyGrant { .. }));
        grants.extend(rest);
        PeerResponse::Joined {
            membership: inner.record.membership.clone(),
            knowledge: within_budget(grants, MAX_REPLY_KNOWLEDGE_BYTES).0,
        }
    }

    /// Signs a new computer's addition (and its person's, for a person invite), hands
    /// it the keys and history of its spaces, and tells the other computers.
    async fn admit_kind(
        self: &Arc<Self>,
        mut inner: tokio::sync::MutexGuard<'_, Inner>,
        admission: Admission,
    ) -> PeerResponse {
        let Admission {
            from,
            group,
            kind,
            issuer,
            invite,
            person,
            computer_name,
            address,
        } = admission;
        let me = self.me();
        let Some(roster) = inner.roster.clone() else {
            return PeerResponse::Refused {
                reason: Refusal::WrongGroup,
            };
        };
        // "Another of my computers" joins the person who made the invite, which
        // is another admin when this computer is letting someone in for them.
        let Some(owner) = roster
            .owner_of(&issuer.unwrap_or(me))
            .map(|member| member.person)
        else {
            return PeerResponse::Refused {
                reason: Refusal::NotAMember,
            };
        };
        let bodies = match kind {
            InviteKind::OwnDevice => vec![MembershipBody::AddDevice {
                person: owner,
                device: from,
                name: computer_name,
                invite,
            }],
            InviteKind::Person { name, role } => vec![
                MembershipBody::AddPerson {
                    person,
                    name,
                    role,
                    invite,
                },
                MembershipBody::AddDevice {
                    person,
                    device: from,
                    name: computer_name,
                    invite,
                },
            ],
        };
        let peers: Vec<PeerAddress> = self.peers(&inner);
        let mut added = Vec::new();
        let mut state = roster;
        for body in bodies {
            let unsigned = state.draft(me, now(), body);
            let op = unsigned
                .clone()
                .sign(self.transport.sign(&unsigned.signing_bytes()));
            let trial = fold(
                group,
                inner
                    .record
                    .membership
                    .iter()
                    .chain(added.iter())
                    .chain(std::iter::once(&op)),
                self.verifier.as_ref(),
            );
            if !trial.applied.contains(&op.hash()) {
                tracing::info!(rejection = ?trial.rejected.get(&op.hash()), "invited computer could not be added");
                return PeerResponse::Refused {
                    reason: Refusal::NotAMember,
                };
            }
            state = trial;
            added.push(op);
        }
        inner.record.membership.extend(added.iter().cloned());
        Self::remember_own(&mut inner.record, from, address);
        self.refold(&mut inner).await;
        // The newcomer can read the history of every space it belongs to: hand it
        // every key held here for those spaces.
        let mut granted = Vec::new();
        let roster_after = inner.roster.clone();
        let held: Vec<(Space, OpHash, [u8; 32])> = std::iter::once(&inner.view)
            .chain(inner.pairs.values())
            .filter(|view| {
                roster_after
                    .as_ref()
                    .is_some_and(|roster| view.space.reaches(roster, &from))
            })
            .flat_map(|view| {
                view.keys
                    .iter()
                    .filter(|(_, lane_key)| !lane_key.grants.contains_key(&from))
                    .filter_map(|(id, _)| {
                        inner.lane_keys.get(id).map(|key| (view.space, *id, *key))
                    })
            })
            .collect();
        let mut granted_spaces = BTreeSet::new();
        for (space, id, key) in held {
            if granted_spaces.contains(&space) {
                inner.dirty_lanes.insert(space.lane(&group));
                self.refold(&mut inner).await;
            }
            if let Some(op) = self.sign_next(&inner, &space, self.grant_body(id, &key, &[from])) {
                inner.record.knowledge.push(op.clone());
                inner.dirty_lanes.insert(space.lane(&group));
                granted_spaces.insert(space);
                granted.push(op);
            }
        }
        if !granted.is_empty() {
            self.refold(&mut inner).await;
        }
        let snapshot = Self::snapshot_record(&mut inner);
        // KeyGrant ops travel first so the newcomer can decrypt round 1 immediately.
        let visible = match &inner.roster {
            Some(roster) => Self::reachable(roster, inner.record.knowledge.clone(), &from),
            None => Vec::new(),
        };
        let (mut grant_ops, rest): (Vec<_>, Vec<_>) = visible
            .into_iter()
            .partition(|op| matches!(&op.unsigned().body, KnowledgeBody::KeyGrant { .. }));
        grant_ops.extend(rest);
        let response = PeerResponse::Joined {
            membership: inner.record.membership.clone(),
            knowledge: within_budget(grant_ops, MAX_REPLY_KNOWLEDGE_BYTES).0,
        };
        let roster_now = inner.roster.clone();
        let shared = Self::shared(&inner);
        let others = peers
            .into_iter()
            .filter(|peer| peer.device != from)
            .collect();
        let parcels = Self::pack(&mut inner, others, &granted);
        drop(inner);
        let _ = self.persist_snapshot(snapshot).await;
        self.broadcast(group, &added, parcels);
        self.emit(GroupEvent::Pairing(PairingStep::PeerConnected))
            .await;
        self.emit(GroupEvent::Pairing(PairingStep::SkipCode)).await;
        self.emit(GroupEvent::Pairing(PairingStep::Admitted { group }))
            .await;
        self.publish_changed(roster_now, shared).await;
        response
    }
}

/// One computer being let into the group: who it is, what its invite was for,
/// and who made that invite (`None`: this computer).
struct Admission {
    from: DeviceId,
    group: GroupId,
    kind: InviteKind,
    issuer: Option<DeviceId>,
    invite: Option<InviteId>,
    person: PersonId,
    computer_name: String,
    address: PeerAddress,
}

/// Serves other computers. Holds the shared handle because admitting a computer
/// broadcasts its addition on owned tasks.
struct GroupHandler(Arc<Groups>);

#[async_trait::async_trait]
impl GossipHandler for GroupHandler {
    async fn received(&self, message: Vec<u8>) {
        self.0.on_audit_gossip(&message).await;
    }
}

#[async_trait::async_trait]
impl PeerHandler for GroupHandler {
    async fn handle(&self, from: DeviceId, request: PeerRequest) -> PeerResponse {
        let groups = &self.0;
        let admitted = {
            let inner = groups.inner.lock().await;
            admits_request(inner.roster.as_ref(), &from, &request)
        };
        if let Err(reason) = admitted {
            return PeerResponse::Refused { reason };
        }
        groups.saw(from).await;
        match request {
            PeerRequest::Join {
                group,
                proof,
                person,
                computer_name,
                from: address,
                ..
            } => {
                groups
                    .admit(from, group, proof, person, computer_name, address)
                    .await
            }
            PeerRequest::Ask { question, .. } => groups.answer(from, &question).await,
            PeerRequest::JoinByCode {
                proof,
                person,
                computer_name,
                from: address,
            } => {
                groups
                    .code_join(from, proof, person, computer_name, address)
                    .await
            }
            PeerRequest::ConfirmJoin { matches } => groups.confirm_join(from, matches).await,
            PeerRequest::PakeStart {
                hint,
                peer_share,
                person,
                computer_name,
                from: address,
                ..
            } => {
                groups
                    .pake_start(from, hint, peer_share, person, computer_name, address)
                    .await
            }
            PeerRequest::PakeConfirm {
                client_confirm,
                matches,
            } => groups.pake_confirm(from, client_confirm, matches).await,
            PeerRequest::Invites { mine, used, .. } => groups.take_invites(from, mine, used).await,
            PeerRequest::Work { id, job, .. } => groups.work(from, id, job).await,
            PeerRequest::WorkNext {
                id, from: offset, ..
            } => groups.work_next(from, id, offset).await,
            PeerRequest::WorkCancel { id, .. } => groups.work_cancel(from, id).await,
            PeerRequest::Training { group, work } => {
                // Membership is already checked. No saved switch opens a run:
                // the training actor serves work only for a run its person
                // started with the group in this app session, and answers
                // "unavailable" otherwise.
                groups.knowledge.training_request(group, from, work).await
            }
            other => groups.serve_peer(from, other).await,
        }
    }
}

impl Groups {
    async fn serve_peer(self: &Arc<Self>, from: DeviceId, request: PeerRequest) -> PeerResponse {
        match request {
            PeerRequest::Sync {
                membership,
                knowledge,
                from: address,
                ..
            } => {
                let mut inner = self.inner.lock().await;
                Self::remember_own(&mut inner.record, from, address);
                let mine_membership: BTreeSet<_> = inner
                    .record
                    .membership
                    .iter()
                    .map(MembershipOp::hash)
                    .collect();
                let mine_knowledge: BTreeSet<_> = inner
                    .record
                    .knowledge
                    .iter()
                    .map(KnowledgeOp::hash)
                    .collect();
                // Looked at where they lie, KeyGrant ops first, and copied only up to
                // the round's size so newcomers can decrypt round 1 immediately.
                let sending = inner.pushing.get(&from);
                let theirs = inner.roster.as_ref().map_or_else(Vec::new, |roster| {
                    let lanes = sovra_core::group::lane_map(roster);
                    let (grants, rest): (Vec<_>, Vec<_>) = inner
                        .record
                        .knowledge
                        .iter()
                        .filter(|op| !knowledge.contains(&op.hash()))
                        .filter(|op| !sending.is_some_and(|sending| sending.contains(&op.hash())))
                        .filter(|op| {
                            lanes
                                .get(&op.unsigned().lane)
                                .is_some_and(|space| space.reaches(roster, &from))
                        })
                        .partition(|op| {
                            matches!(&op.unsigned().body, KnowledgeBody::KeyGrant { .. })
                        });
                    take_within_budget(grants.into_iter().chain(rest), MAX_REPLY_KNOWLEDGE_BYTES)
                });
                PeerResponse::Synced {
                    membership: inner
                        .record
                        .membership
                        .iter()
                        .filter(|op| !membership.contains(&op.hash()))
                        .cloned()
                        .collect(),
                    knowledge: theirs,
                    want_membership: membership.difference(&mine_membership).copied().collect(),
                    want_knowledge: knowledge.difference(&mine_knowledge).copied().collect(),
                }
            }
            PeerRequest::SyncCheck {
                membership,
                knowledge,
                contributor_lanes,
                from: address,
                ..
            } => {
                let mut inner = self.inner.lock().await;
                Self::remember_own(&mut inner.record, from, address);
                let sending = inner.pushing.get(&from).is_some_and(|ops| !ops.is_empty());
                let my_digests = sovra_core::group::knowledge_digests(&inner.record.knowledge);
                let same = !sending
                    && membership == Self::membership_digest(&inner.record)
                    && inner.roster.as_ref().is_some_and(|roster| {
                        let my_contrib = roster
                            .owner_of(&self.me())
                            .map(|m| {
                                authored_lane_digests(roster, &m.person, &inner.record.knowledge)
                            })
                            .unwrap_or_default();
                        let their_contrib = if contributor_lanes.is_empty() {
                            roster
                                .owner_of(&from)
                                .map(|m| {
                                    authored_lane_digests(
                                        roster,
                                        &m.person,
                                        &inner.record.knowledge,
                                    )
                                })
                                .unwrap_or_default()
                        } else {
                            contributor_lanes
                        };
                        sovra_core::group::same_knowledge_checked(
                            roster,
                            (&self.me(), &my_digests, &my_contrib),
                            (&from, &knowledge, &their_contrib),
                        )
                    });
                PeerResponse::SyncChecked { same }
            }
            PeerRequest::GetBlobChunk { hash, .. } => {
                let allowed = {
                    let inner = self.inner.lock().await;
                    inner.roster.as_ref().is_some_and(|roster| {
                        roster.admits(&from)
                            && roster
                                .role_of(&from)
                                .is_some_and(sovra_core::group::Role::reads)
                            && inner
                                .chunk_index
                                .get(&hash)
                                .is_some_and(|space| space.reaches(roster, &from))
                    })
                };
                if !allowed {
                    return PeerResponse::Refused {
                        reason: Refusal::NotAMember,
                    };
                }
                match self.blobs.get(&hash).await {
                    Some(data) => PeerResponse::BlobChunk { hash, data },
                    None => PeerResponse::Refused {
                        reason: Refusal::Malformed,
                    },
                }
            }
            PeerRequest::HeadDigest {
                lane, count, head, ..
            } => {
                let needs_sync = {
                    let inner = self.inner.lock().await;
                    let lane_count = inner
                        .record
                        .knowledge
                        .iter()
                        .filter(|op| op.unsigned().lane == lane)
                        .count() as u64;
                    let have_head =
                        head.is_none_or(|h| inner.record.knowledge.iter().any(|op| op.hash() == h));
                    count > lane_count || !have_head
                };
                if needs_sync {
                    self.resync_wanted
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                    self.resync.notify_one();
                }
                PeerResponse::Accepted
            }
            PeerRequest::Push {
                membership,
                knowledge,
                ..
            } => {
                self.merge(membership, knowledge).await;
                PeerResponse::Accepted
            }
            PeerRequest::AuditSync { have, .. } => {
                let inner = self.inner.lock().await;
                PeerResponse::AuditEntries {
                    entries: inner.fleet.entries_after(&inner.audit, &self.me(), &have),
                }
            }
            PeerRequest::Join { .. }
            | PeerRequest::Ask { .. }
            | PeerRequest::JoinByCode { .. }
            | PeerRequest::ConfirmJoin { .. }
            | PeerRequest::PakeStart { .. }
            | PeerRequest::PakeConfirm { .. }
            | PeerRequest::Work { .. }
            | PeerRequest::WorkNext { .. }
            | PeerRequest::WorkCancel { .. }
            | PeerRequest::Training { .. }
            | PeerRequest::Invites { .. } => PeerResponse::Refused {
                reason: Refusal::Malformed,
            },
        }
    }

    /// Federated recall, asking side: sends `question` to every other computer in the
    /// group at once and turns their answers into attributed evidence. Computers that
    /// do not answer are skipped for a while so recall never keeps waiting on them.
    async fn ask_group(&self, question: &str) -> Vec<sovra_core::GroupEvidence> {
        let (group_id, group_name) = {
            let inner = self.inner.lock().await;
            if !inner.record.federated.ask {
                return Vec::new();
            }
            (
                inner.record.group.map(|g| g.to_hex()),
                inner.roster.as_ref().map(|r| r.name.clone()),
            )
        };
        self.ask_peers(question, false)
            .await
            .into_iter()
            .enumerate()
            .map(|(index, (device, answer))| sovra_core::GroupEvidence {
                group_id: group_id.clone(),
                group_name: group_name.clone(),
                citation: format!("group-ask:{}:{index}", &device.to_hex()[..12]),
                statement: answer.statement,
                shared_by: answer.from,
                computer: answer.computer,
                shared_at: answer.recorded_at,
                valid_at: None,
                disputed: false,
                agreed_by: 0,
            })
            .collect()
    }

    /// Asks every other computer in the group at once. Used by recall (when asking is
    /// on) and by "Ask my group", which is itself the person's say-so for that question.
    /// `explicit` (the person pressed Ask) asks even computers on a cooldown.
    async fn ask_peers(
        &self,
        question: &str,
        explicit: bool,
    ) -> Vec<(DeviceId, sovra_core::group::GroupAnswer)> {
        let Some(question) = check_ask(question) else {
            return Vec::new();
        };
        let (group, peers) = {
            let inner = self.inner.lock().await;
            let Some(roster) = inner.roster.clone() else {
                return Vec::new();
            };
            let at = now();
            let peers: Vec<(PeerAddress, String, String)> = self
                .peers(&inner)
                .into_iter()
                .filter(|peer| {
                    explicit
                        || inner
                            .quiet_until
                            .get(&peer.device)
                            .is_none_or(|until| *until <= at)
                })
                .map(|peer| {
                    let member = roster.owner_of(&peer.device);
                    let person = member.map(|m| m.name.clone()).unwrap_or_default();
                    let computer = member
                        .and_then(|m| m.devices.get(&peer.device))
                        .map(|entry| entry.name.clone())
                        .unwrap_or_default();
                    (peer, person, computer)
                })
                .collect();
            (roster.group, peers)
        };
        let asks = peers.into_iter().map(|(peer, person, computer)| {
            let request = PeerRequest::Ask {
                group,
                question: question.clone(),
            };
            async move {
                let answer =
                    tokio::time::timeout(ASK_TIMEOUT, self.transport.request(&peer, request)).await;
                (peer.device, person, computer, answer)
            }
        });
        let answers = futures::future::join_all(asks).await;
        let mut evidence = Vec::new();
        let mut quiet = Vec::new();
        let mut answered = Vec::new();
        for (device, person, computer, answer) in answers {
            match answer {
                Ok(Ok(PeerResponse::Answered { items })) => {
                    answered.push(device);
                    for item in items {
                        evidence.push((
                            device,
                            sovra_core::group::GroupAnswer {
                                statement: item.statement,
                                from: person.clone(),
                                computer: computer.clone(),
                                recorded_at: item.recorded_at,
                            },
                        ));
                    }
                }
                _ => quiet.push(device),
            }
        }
        if !quiet.is_empty() || !answered.is_empty() {
            let until = Timestamp(now().0.saturating_add(ASK_COOLDOWN_MS));
            let mut inner = self.inner.lock().await;
            for device in quiet {
                inner.quiet_until.insert(device, until);
            }
            for device in answered {
                inner.quiet_until.remove(&device);
            }
        }
        evidence
    }
}

/// What to say when someone tries to join without naming their computer.
fn unnamed_computer() -> GroupProblem {
    GroupProblem::Other(format!(
        "Give this computer a name first, like “Grandad's laptop”. A name can be up to {} characters.",
        sovra_core::group::MAX_NAME_CHARS
    ))
}

fn membership_problem(rejection: Rejection) -> GroupProblem {
    match rejection {
        Rejection::NotAllowed => GroupProblem::NotAllowed,
        Rejection::WouldLeaveNoAdmin => GroupProblem::LastAdmin,
        Rejection::InvalidName => GroupProblem::Other(format!(
            "Names need 1 to {} characters.",
            sovra_core::group::MAX_NAME_CHARS
        )),
        Rejection::AlreadyPresent => GroupProblem::Other("That's already in the group.".into()),
        Rejection::UnknownTarget => {
            GroupProblem::Other("That person or computer isn't in the group any more.".into())
        }
        other => GroupProblem::Other(format!("That change wasn't accepted ({other:?}).")),
    }
}

fn knowledge_problem(rejection: KnowledgeRejection) -> GroupProblem {
    match rejection {
        KnowledgeRejection::NotAllowed => {
            GroupProblem::Other("Only the person who shared it, or an admin, can do that.".into())
        }
        KnowledgeRejection::UnknownDetail => {
            GroupProblem::Other("That shared detail isn't on this computer yet.".into())
        }
        KnowledgeRejection::InvalidDetail => {
            GroupProblem::Other("That detail is empty or too long.".into())
        }
        other => GroupProblem::Other(format!("That wasn't shared ({other:?}).")),
    }
}

fn refusal_problem(reason: Refusal) -> GroupProblem {
    match reason {
        Refusal::InviteExpired => GroupProblem::InviteExpired,
        Refusal::InviteUsed => GroupProblem::InviteUsed,
        Refusal::InviteUnknown | Refusal::WrongGroup | Refusal::Malformed => {
            GroupProblem::BadInvite
        }
        Refusal::NotAMember => GroupProblem::NotAllowed,
        Refusal::NotHelping => {
            GroupProblem::Other("That computer isn't helping with work right now.".into())
        }
        Refusal::NotAnswering => {
            GroupProblem::Other("That computer isn't answering questions from the group.".into())
        }
        Refusal::NotTraining => GroupProblem::Other(
            "That computer is not helping the group train. The owner turns that on separately."
                .into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use sha2::{Digest as _, Sha256};
    use sovra_core::group::{KnowledgeView, LaneId, UnsignedKnowledge, fold_knowledge};

    use super::*;

    #[tokio::test]
    async fn finished_group_tasks_are_let_go_instead_of_piling_up() {
        let tasks = Arc::new(std::sync::Mutex::new(tokio::task::JoinSet::new()));
        let spawn = spawner(&tasks, &tokio::runtime::Handle::current());
        for _ in 0..2_000 {
            spawn(Box::pin(async {}));
            tokio::task::yield_now().await;
        }
        let held = tasks.lock().expect("not poisoned").len();
        assert!(held < 100, "{held} finished tasks are still held");
    }

    #[test]
    fn a_full_or_stopped_group_worker_reports_failure_instead_of_dropping_requests() {
        let (commands, receiver) = async_channel::bounded(1);
        let worker = GroupRuntime {
            summary: tokio::sync::watch::channel(String::new()).1,
            now: tokio::sync::watch::channel(live_projects::GroupsNow::Starting).1,
            commands,
            knowledge: GroupKnowledge::default(),
            closed: async_channel::bounded(1).1,
            tasks: Arc::new(std::sync::Mutex::new(tokio::task::JoinSet::new())),
        };
        assert!(worker.send(GroupCommand::Load).is_ok());
        assert!(worker.send(GroupCommand::Load).is_err());
        assert_eq!(
            receiver.try_recv().expect("first request retained"),
            GroupCommand::Load
        );
        assert!(worker.send(GroupCommand::Load).is_ok());
        drop(receiver);
        assert!(worker.send(GroupCommand::Load).is_err());
    }

    fn signature(device: &DeviceId, message: &[u8]) -> sovra_core::group::Signature {
        let first: [u8; 32] =
            Sha256::digest([b"sig".as_slice(), device.as_bytes(), message].concat()).into();
        let mut bytes = [0u8; 64];
        bytes[..32].copy_from_slice(&first);
        bytes[32..].copy_from_slice(&first);
        sovra_core::group::Signature(bytes)
    }

    struct Fake;
    impl SignatureVerifier for Fake {
        fn verify(
            &self,
            signer: &DeviceId,
            message: &[u8],
            signature_bytes: &sovra_core::group::Signature,
        ) -> bool {
            signature(signer, message) == *signature_bytes
        }
    }

    /// Mum's group with one detail Dad shared.
    fn view_with_dads_detail() -> KnowledgeView {
        let (mum, dad) = (DeviceId([1; 32]), DeviceId([2; 32]));
        let nonce = [3; 16];
        let group = GroupId::derive(&mum, &nonce);
        let mut ops = Vec::new();
        let genesis = UnsignedOp {
            group,
            author: mum,
            seq: 1,
            prev: None,
            deps: Vec::new(),
            at: Timestamp(1),
            body: MembershipBody::Genesis {
                name: "Family".into(),
                nonce,
                founder: PersonId([10; 32]),
                founder_name: "Mum".into(),
                device_name: "Laptop".into(),
            },
        };
        ops.push(
            genesis
                .clone()
                .sign(signature(&mum, &genesis.signing_bytes())),
        );
        for body in [
            MembershipBody::AddPerson {
                person: PersonId([20; 32]),
                name: "Dad".into(),
                role: sovra_core::group::Role::Member,
                invite: None,
            },
            MembershipBody::AddDevice {
                person: PersonId([20; 32]),
                device: dad,
                name: "Desktop".into(),
                invite: None,
            },
        ] {
            let draft = fold(group, &ops, &Fake).draft(mum, Timestamp(2), body);
            ops.push(draft.clone().sign(signature(&mum, &draft.signing_bytes())));
        }
        let roster = fold(group, &ops, &Fake);
        let lane = LaneId::whole_group(&group);
        let share: UnsignedKnowledge = fold_knowledge(&roster, lane, &[], &Fake)
            .draft(
                dad,
                Timestamp(3),
                KnowledgeBody::Share {
                    text: "The boiler service is booked for 12 March".into(),
                    about: Vec::new(),
                    valid_at: None,
                    replaces: Vec::new(),
                },
            )
            .expect("lane");
        let op = share.clone().sign(signature(&dad, &share.signing_bytes()));
        let list = fold_knowledge(&roster, lane, std::slice::from_ref(&op), &Fake)
            .draft(
                dad,
                Timestamp(4),
                KnowledgeBody::ShareArtifact {
                    title: "Shopping list".into(),
                    kind: sovra_core::artifacts::ArtifactKind::Checklist,
                    language: String::new(),
                    content: "- oat milk\n- eggs\n- bread".into(),
                    replaces: Vec::new(),
                    origin: String::new(),
                },
            )
            .expect("lane");
        let list = list.clone().sign(signature(&dad, &list.signing_bytes()));
        fold_knowledge(&roster, lane, &[op, list], &Fake)
    }

    struct Empty;
    #[async_trait::async_trait]
    impl sovra_core::MemoryReader for Empty {
        async fn search(
            &self,
            _query: sovra_core::MemorySearch,
        ) -> Result<sovra_core::MemoryContext, sovra_core::MemoryError> {
            Ok(sovra_core::MemoryContext::default())
        }
    }

    #[tokio::test]
    async fn a_project_is_held_by_a_group_only_while_it_is_shared_there() {
        let groups = GroupKnowledge::default();
        let mut project = SharedArtifact {
            id: OpHash([7; 32]),
            title: "Office move".into(),
            kind: sovra_core::artifacts::ArtifactKind::Document,
            language: SHARED_PROJECT.into(),
            content: "".into(),
            author: DeviceId([1; 32]),
            person: None,
            shared_by: "Sam".into(),
            computer: "Desk".into(),
            shared_at: Timestamp(1),
            replaces: Vec::new(),
            status: sovra_core::group::DetailStatus::Current,
            from_former_member: false,
            origin: "office".into(),
            space: Space::Group,
        };
        let held = async |project: &SharedArtifact| {
            let mut view = KnowledgeView::default();
            view.artifacts.insert(project.id, project.clone());
            groups.0.write().await.insert(
                0,
                VisibleGroup {
                    id: "Office".into(),
                    name: "Office".into(),
                    views: vec![Arc::new(view)],
                    members: std::collections::BTreeMap::new(),
                    departments: std::collections::BTreeMap::new(),
                },
            );
            (
                groups.holds_project("office").await,
                groups.holds_project("another").await,
            )
        };
        assert_eq!(held(&project).await, (true, false));
        project.status = sovra_core::group::DetailStatus::Redacted;
        assert_eq!(held(&project).await, (false, false));
    }

    #[tokio::test]
    async fn map_pages_visible_group_spaces_and_omits_redacted_details() {
        let groups = GroupKnowledge::default();
        let template = view_with_dads_detail()
            .details
            .into_values()
            .next()
            .unwrap();
        let mut lanes = [KnowledgeView::default(), KnowledgeView::default()];
        for n in 0..35u8 {
            let mut d = template.clone();
            d.id = OpHash([n; 32]);
            d.text = format!("Observation {n}");
            if n == 33 {
                d.status = sovra_core::group::DetailStatus::Redacted;
            }
            lanes[usize::from(n % 2)].details.insert(d.id, d);
        }
        for (n, name, views) in [(0, "Family", Vec::from(lanes)), (1, "Office", Vec::new())] {
            groups.0.write().await.insert(
                n,
                VisibleGroup {
                    id: name.into(),
                    name: name.into(),
                    views: views.into_iter().map(Arc::new).collect(),
                    members: std::collections::BTreeMap::new(),
                    departments: std::collections::BTreeMap::new(),
                },
            );
        }
        let mut map = groups.map_page(true, None).await;
        assert!(map.nodes.contains_key("group:Office"));
        let Some(sovra_core::knowledge_map::Branch::GroupRecords(group, after)) =
            map.branches["group:Family"].clone()
        else {
            panic!("the group needs another page");
        };
        map.merge(groups.map_page(true, Some((&group, after))).await);
        assert_eq!(
            map.nodes
                .keys()
                .filter(|id| id.starts_with("shared:"))
                .count(),
            34
        );
        assert_eq!(map.branches["group:Family"], None);
        assert!(
            !map.nodes
                .contains_key(&format!("shared:{}", OpHash([33; 32]).to_hex()))
        );
    }

    #[tokio::test]
    async fn a_helpers_recall_carries_shared_group_details_with_who_shared_them() {
        let family = GroupId([1; 32]);
        let notes_of = |group: GroupId| {
            let reads = FromGroup::for_chat_in(None, group);
            Some(Notes::asked_by_an_ai(reads, reads))
        };
        let knowledge = GroupKnowledge::default();
        knowledge.0.write().await.insert(
            0,
            VisibleGroup {
                name: "Family".into(),
                id: family.to_hex(),
                views: vec![Arc::new(view_with_dads_detail())],
                members: std::collections::BTreeMap::new(),
                departments: std::collections::BTreeMap::new(),
            },
        );
        let reader = knowledge
            .wrap(Some(Arc::new(Empty)), notes_of(family))
            .expect("wraps an existing reader");
        let context = reader
            .search(sovra_core::MemorySearch {
                text: "when is the boiler serviced".into(),
                entity: None,
                valid_at: None,
                known_at: None,
            })
            .await
            .expect("searches");
        assert_eq!(context.group.len(), 1);
        let evidence = &context.group[0];
        assert_eq!(evidence.shared_by, "Dad");
        assert_eq!(evidence.computer, "Desktop");
        assert_eq!(evidence.group_name.as_deref(), Some("Family"));
        assert!(evidence.statement.contains("12 March"));
        assert!(evidence.citation.starts_with("group:"));
        assert!(!evidence.disputed);

        let context = reader
            .search(sovra_core::MemorySearch {
                text: "what is on our shopping list".into(),
                entity: None,
                valid_at: None,
                known_at: None,
            })
            .await
            .expect("searches");
        let list = context
            .group
            .iter()
            .find(|evidence| evidence.citation.starts_with("group-artifact:"))
            .expect("the shared list is recalled");
        assert_eq!(list.shared_by, "Dad");
        assert!(list.statement.contains("Shopping list") && list.statement.contains("oat milk"));

        assert!(
            knowledge.wrap(None, notes_of(family)).is_none(),
            "no personal reader (untrusted sender, remembering paused) means no group reader"
        );
        for group in [None, notes_of(GroupId([2; 32]))] {
            let reader = knowledge
                .wrap(Some(Arc::new(Empty)), group.clone())
                .expect("the personal reader stays");
            let context = reader
                .search(sovra_core::MemorySearch {
                    text: "when is the boiler serviced".into(),
                    ..sovra_core::MemorySearch::default()
                })
                .await
                .expect("searches");
            let group = group.map(|notes| notes.reads);
            assert!(context.group.is_empty(), "{group:?} is not Family");
        }
    }

    #[test]
    fn addr_priority_prefers_lan_ipv4_over_virtual_and_link_local() {
        let mut addrs = vec![
            "169.254.1.2:4000".to_owned(),
            "[fe80::1]:4000".to_owned(),
            "172.17.0.1:4000".to_owned(),
            "100.100.10.5:4000".to_owned(),
            "10.0.1.5:4000".to_owned(),
            "192.168.1.42:4000".to_owned(),
            "127.0.0.1:4000".to_owned(),
        ];
        addrs.sort_by_key(|text| addr_priority(text));
        addrs.retain(|text| addr_priority(text) < 5);
        addrs.truncate(2);
        assert_eq!(addrs, vec!["192.168.1.42:4000", "10.0.1.5:4000"]);
    }

    #[test]
    fn admitted_cache_tracks_devices_across_slots() {
        let knowledge = GroupKnowledge::default();
        let a = DeviceId([1; 32]);
        let b = DeviceId([2; 32]);
        let c = DeviceId([3; 32]);
        knowledge.set_admitted(0, BTreeSet::from([a, b]));
        knowledge.set_admitted(1, BTreeSet::from([b, c]));
        assert!(knowledge.knows(&a));
        assert!(knowledge.knows(&b));
        assert!(knowledge.knows(&c));
        knowledge.set_admitted(0, BTreeSet::new());
        assert!(!knowledge.knows(&a));
        assert!(knowledge.knows(&b));
        assert!(knowledge.knows(&c));
    }

    #[tokio::test]
    async fn recall_labels_the_spaces_of_the_one_group_it_reads() {
        let dept_id = OpHash([9; 32]);
        let dept_space = Space::Department { id: dept_id };
        let pair_space = Space::pair(PersonId([1; 32]), PersonId([2; 32]));

        let mut dept_view = view_with_dads_detail();
        dept_view.space = dept_space;
        let mut dept_detail = dept_view
            .details
            .values()
            .next()
            .expect("template detail exists")
            .clone();
        dept_detail.id = OpHash([10; 32]);
        dept_detail.text = "The legal boiler contract expires on 12 March".into();
        dept_view.details.clear();
        dept_view.details.insert(dept_detail.id, dept_detail);

        let mut pair_view = KnowledgeView::default();
        pair_view.space = pair_space;
        let mut pair_detail = view_with_dads_detail()
            .details
            .into_values()
            .next()
            .expect("template detail exists");
        pair_detail.id = OpHash([11; 32]);
        pair_detail.text = "Direct boiler reminder for Tuesday".into();
        pair_view.details.insert(pair_detail.id, pair_detail);

        // Nothing was ever shared with only one person of Family.
        let mut unused = KnowledgeView::default();
        unused.space = pair_space;

        let (family, work) = (GroupId([1; 32]), GroupId([2; 32]));
        let knowledge = GroupKnowledge::default();
        knowledge.0.write().await.insert(
            0,
            VisibleGroup {
                name: "Family".into(),
                id: family.to_hex(),
                views: vec![Arc::new(view_with_dads_detail()), Arc::new(unused)],
                members: std::collections::BTreeMap::new(),
                departments: std::collections::BTreeMap::new(),
            },
        );
        knowledge.0.write().await.insert(
            1,
            VisibleGroup {
                name: "Work".into(),
                id: work.to_hex(),
                views: vec![Arc::new(dept_view), Arc::new(pair_view)],
                members: std::collections::BTreeMap::new(),
                departments: std::collections::BTreeMap::from([(dept_id, "Legal".into())]),
            },
        );

        let seen_by = async |group: GroupId, seen_by: SeenBy| {
            let mut context = sovra_core::MemoryContext::default();
            let reads = FromGroup { group, seen_by };
            let notes = Notes::asked_by_an_ai(reads, reads);
            knowledge.add_to(&mut context, "boiler", &notes).await;
            let mut labels: Vec<String> = (context.group.into_iter())
                .filter_map(|item| item.group_name)
                .collect();
            labels.sort();
            labels.dedup();
            labels
        };
        let labels = async |group: GroupId| seen_by(group, SeenBy::Me).await;
        assert_eq!(labels(family).await, ["Family"]);
        assert_eq!(labels(work).await, ["Work · Direct", "Work · Legal"]);
        assert_eq!(labels(GroupId([3; 32])).await, [] as [String; 0]);

        // All of Family's notes are for everyone in it. Work has others.
        for (group, all) in [(family, SeenBy::Everyone), (work, SeenBy::Me)] {
            assert_eq!(knowledge.notes_seen_by(group).await, all);
        }

        // What goes out to everyone by itself is written only from what everyone sees,
        // and what goes to one part of the group from that part's notes at most.
        let none = [] as [String; 0];
        assert_eq!(seen_by(family, SeenBy::Everyone).await, ["Family"]);
        assert_eq!(seen_by(work, SeenBy::Everyone).await, none);
        assert_eq!(
            seen_by(work, SeenBy::Only(dept_space)).await,
            ["Work · Legal"]
        );
        assert_eq!(
            seen_by(work, SeenBy::Only(pair_space)).await,
            ["Work · Direct"]
        );

        // Which of them has something is known without asking anyone.
        let mut found = knowledge.clearly_about("the boiler", |_, _| true).await;
        found.sort();
        assert_eq!(found, [family, work]);
        let found = knowledge
            .clearly_about("the boiler", |id, _| id == work)
            .await;
        assert_eq!(found, [work]);
        let whole = |_, space| space == Space::Group;
        let found = knowledge.clearly_about("the boiler", whole).await;
        assert_eq!(found, [family], "Work has only notes of a part of it");
        let found = knowledge.clearly_about("a poem about the sea", |_, _| true);
        assert_eq!(found.await, Vec::<GroupId>::new());
    }
}
