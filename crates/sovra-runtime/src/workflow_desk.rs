//! The workflow desk: keeps each workflow as an artifact, changes it only
//! through the checked edits, and saves before it tells anyone.
//!
//! `sovra_core::workflow_desk` decides; this file reads and writes.
//!
//! - **One worker, one command at a time.** Every command goes through one
//!   queue, so two changes to a workflow are made one after the other and
//!   never mixed.
//! - **Saved first.** The working copy is the artifact's content. It is
//!   written, and the write acknowledged, before the event that says it
//!   changed. Closing Sovra straight after an event loses nothing.
//! - **Two things are saved.** The workflow itself is an artifact
//!   (`ArtifactKind::Workflow`), with its kept versions. Beside it the desk
//!   keeps one small record for each workflow (`DeskRecord`): whether it is
//!   on, which version is in use, who changed it, and what waits for an
//!   answer. Only an artifact that has such a record is a workflow here.
//! - **Undo is for this run.** The way back from a change is kept in memory
//!   and is never saved.

mod shortcuts;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_channel::{Receiver, Sender};
use async_trait::async_trait;
use sovra_core::artifacts::{
    Artifact, ArtifactDraft, ArtifactEvent, ArtifactKind, ArtifactSource, ArtifactVersion,
    clean_title,
};
use sovra_core::chat_group::FromGroup;
use sovra_core::workflow_desk::{
    Asked, CHANGED_WHILE_READING, ChangeKind, DESK_RECORD, Decision, Deleted, DeskCommand,
    DeskEvent, DeskFailure, DeskRecord, DeskRefusal, GONE, HelperAnswer, HelperRequest, InUse,
    KeptWhy, MAX_PICKED_FOLDER_BYTES, MAX_WORKFLOWS, PersonAt, Proposal, ProposalId, Proposer,
    RUNS_WHEN_PRESSED, Settled, Tried, TurnOnFacts, TurnedOff, UNTITLED, ViewParts, WorkflowRow,
    WorkflowStanding, WorkflowView, decide, evaluate_proposal, order_rows, saved_text,
    starts_by_itself, turn_on_blockers, version_in_use, version_with_hash, view, widened_words,
};
use sovra_core::workflow_files::WorkflowFiles;
use sovra_core::workflow_runs::{
    CHANGED_BEFORE_THE_RUN, NotYet, RunFacts, WhyNot, WhyWaiting, may_run_now,
};
use sovra_core::workflows::{
    ActionCatalogue, Applied, Definition, DefinitionHash, Edit, EditHistory, StepId, Widening,
    WorkflowError, WorkflowId, apply_edits, apply_reverse, check, connected_tool, widenings,
};
use sovra_core::{Event, MemoryStore, Timestamp};
use tokio::sync::{Notify, oneshot};

use crate::artifacts::ArtifactRuntime;
use crate::chat_group::TurnMark;
use crate::workflow_door::{Inside, WorkflowDoor};
use crate::workflows::{DefinitionSource, LiveActions};

pub(crate) use shortcuts::ShortcutLink;

/// Changes that may wait their turn. A drag sends many small ones.
const QUEUE: usize = 256;
/// How long stopping waits for a change that is being saved.
const STOP_WAIT: Duration = Duration::from_secs(10);

const NOT_SAVED: &str = "Sovra could not save this change, so it was not made. Try again.";
const COULD_NOT_OPEN: &str = "Your workflows could not be opened. Try again.";
const BUSY: &str = "Too many changes are waiting. Wait a moment and try again.";
const NOT_DELETED: &str = "Sovra could not delete this workflow. It is still saved.";
const DESK_CLOSED: &str = "The part of Sovra that keeps workflows has shut down.";
/// How long a folder a person picked may take to be found before they are
/// told it took too long.
const FOLDER_WAIT: Duration = Duration::from_secs(5);
/// How many picked folders are looked at at once. A disk that does not
/// answer keeps its place until it does, so this also bounds what such a
/// disk can hold up.
const FOLDERS_AT_ONCE: usize = 4;
const NO_FOLDERS: &str = "This copy of Sovra cannot look at folders.";
const FOLDER_TOO_SLOW: &str = "Sovra could not find that folder in time. It may be on a disk \
                               that is slow or not connected. Try again.";
const FOLDER_NOT_LOOKED: &str = "Sovra could not look at that folder. Try again.";
const FOLDERS_BUSY: &str = "Sovra is still looking at other folders. Try again in a moment.";
const FOLDER_TOO_LONG: &str = "That folder's location is too long for Sovra to keep.";
/// How long the first look at the saved workflows waits for the connected apps
/// to be read. It is one small file, unless the computer keeps Sovra from it.
const APPS_WAIT: Duration = Duration::from_secs(10);
/// How long nobody may have changed a workflow that is on before a change with
/// nothing new to the person in it goes live. A field is saved as it is typed
/// in, and half a sentence is not to be sent.
const SETTLES_AFTER: Duration = Duration::from_secs(5);
/// When it is tried again for a change that could not be saved as live.
const SETTLES_AGAIN_AFTER: Duration = Duration::from_secs(60);
/// How long the desk waits to learn whether anybody is signed in, just after
/// Sovra opened or was unlocked, before it says that Sovra is still starting.
const SIGN_IN_WAIT: Duration = Duration::from_secs(10);
/// How many versions of workflows the definition source keeps at hand.
const VERSIONS_AT_HAND: usize = 64;

/// Who inside Sovra asks the desk.
#[derive(Clone, Default)]
enum Asker {
    /// Sovra itself, for the person. It reads every workflow.
    #[default]
    Sovra,
    /// The helper in one turn of a chat. What it writes is marked with what that turn can
    /// hold, and a workflow that turn may not read is not there for it.
    Turn(TurnMark),
}

enum Message {
    Command(DeskCommand),
    /// A command from inside Sovra. Whoever sent it is handed the event that
    /// answers it. The screens are told of what it changed, as for any
    /// command, and of nothing else: a `quiet` one only reads, and its answer
    /// is the asker's alone, and so is a refusal or a failure, which changed
    /// nothing.
    Asked {
        command: DeskCommand,
        quiet: bool,
        asker: Asker,
        reply: oneshot::Sender<DeskEvent>,
    },
    /// Where a workflow stands for whoever wants to run it.
    Standing {
        id: WorkflowId,
        reply: oneshot::Sender<Result<WorkflowStanding, String>>,
    },
    /// One kept version of a workflow, by its hash.
    Version {
        id: WorkflowId,
        hash: DefinitionHash,
        reply: oneshot::Sender<Result<Option<Definition>, String>>,
    },
    /// The chat a workflow was built in or last run from.
    HomeChat {
        id: WorkflowId,
        reply: oneshot::Sender<Option<String>>,
    },
    /// The group whose words a workflow can hold.
    FromGroup {
        id: WorkflowId,
        reply: oneshot::Sender<Result<Option<FromGroup>, String>>,
    },
    /// Which of these workflows a person turned off.
    OffAmong {
        ids: BTreeSet<WorkflowId>,
        reply: oneshot::Sender<Result<BTreeMap<WorkflowId, TurnedOff>, String>>,
    },
    /// A person pressed **Run**.
    Pressed {
        press: PressedRun,
        reply: oneshot::Sender<Result<WorkflowStanding, NotYet>>,
    },
    /// Which of these workflows a person deleted.
    DeletedAmong {
        ids: BTreeSet<WorkflowId>,
        reply: oneshot::Sender<Result<BTreeSet<WorkflowId>, String>>,
    },
    /// Which workflows are on.
    WhichAreOn {
        reply: oneshot::Sender<Result<BTreeSet<WorkflowId>, String>>,
    },
    /// A try of a workflow ended, and whatever runs workflows says how. The
    /// desk knows nothing more of who sent it.
    Tried {
        id: WorkflowId,
        tried: Tried,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// **Delete** was pressed on the Artifacts page. A workflow is deleted by
    /// the desk's rules wherever the request comes from.
    DeleteArtifact {
        id: String,
    },
}

/// What waits for the desk, and whether it was asked after the door had shut.
///
/// The desk finds out a moment later than the door. What a person did before
/// the door shut is still saved then, and what is asked after it is not done.
struct Letter {
    message: Message,
    too_late: bool,
}

/// The one way into the desk's queue.
#[derive(Clone)]
struct Letterbox {
    letters: Sender<Letter>,
    door: WorkflowDoor,
}

impl Letterbox {
    fn letter(&self, message: Message) -> Letter {
        let too_late = match self.door.why_shut() {
            Some(WhyWaiting::Locked | WhyWaiting::SignedOut | WhyWaiting::MovingData) => true,
            // It opens in a moment, or says why it does not.
            Some(WhyWaiting::StartingUp) | None => false,
        };
        Letter { message, too_late }
    }

    /// Without waiting. `false` when there is no room.
    fn try_send(&self, message: Message) -> bool {
        self.letters.try_send(self.letter(message)).is_ok()
    }

    async fn send(&self, message: Message) -> Result<(), String> {
        self.letters
            .send(self.letter(message))
            .await
            .map_err(|_| DESK_CLOSED.to_owned())
    }
}

pub(crate) struct WorkflowDesk {
    messages: Letterbox,
    events: Sender<Event>,
    titles: WorkflowTitles,
    catalogue: DeskCatalogue,
    folders: Folders,
    /// Told each time a workflow is deleted.
    deleted: Arc<Notify>,
    /// Told each workflow that was turned on or off, or deleted.
    turned: Arc<TurnedOnOrOff>,
    task: tokio::task::JoinHandle<()>,
}

/// The workflows that were turned on or off, or deleted, since someone last
/// asked. A name is in it once however often it happened, so it holds no more
/// than there are workflows and the desk never waits for whoever listens.
#[derive(Default)]
struct TurnedOnOrOff {
    since: Mutex<BTreeSet<WorkflowId>>,
    rung: Notify,
}

impl TurnedOnOrOff {
    fn note(&self, id: &WorkflowId) {
        self.since
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.clone());
        self.rung.notify_one();
    }

    fn take(&self) -> BTreeSet<WorkflowId> {
        std::mem::take(&mut *self.since.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Finds where a folder a person picked really is.
///
/// It asks the file port, which blocks, so the look-up runs off the async
/// threads and off the desk's own queue: a slow disk holds up no save and no
/// other answer. The location is never logged.
#[derive(Clone)]
struct Folders {
    /// What looks at this computer's folders. `None` when Sovra was started
    /// without one.
    files: Option<Arc<dyn WorkflowFiles>>,
    events: Sender<Event>,
    handle: tokio::runtime::Handle,
    at_once: Arc<tokio::sync::Semaphore>,
}

impl Folders {
    fn answer(request_id: u64, folder: Result<String, String>) -> Event {
        Event::WorkflowDesk(DeskEvent::FolderResolved { request_id, folder })
    }

    /// Looks the folder up and tells the screens, under `request_id`.
    fn resolve(&self, request_id: u64, location: String) {
        let refused = |why: &str| {
            let _ = self
                .events
                .try_send(Self::answer(request_id, Err(why.to_owned())));
        };
        let Some(files) = self.files.clone() else {
            return refused(NO_FOLDERS);
        };
        if location.len() > MAX_PICKED_FOLDER_BYTES {
            return refused(FOLDER_TOO_LONG);
        }
        let Ok(place) = Arc::clone(&self.at_once).try_acquire_owned() else {
            return refused(FOLDERS_BUSY);
        };
        let events = self.events.clone();
        self.handle.spawn(async move {
            let looking = tokio::task::spawn_blocking(move || {
                // Held until the disk has answered, however long ago the
                // person was told it took too long.
                let _place = place;
                files.real_folder(&location)
            });
            let folder = match tokio::time::timeout(FOLDER_WAIT, looking).await {
                Ok(Ok(folder)) => folder,
                Ok(Err(_)) => {
                    tracing::warn!(request_id, "looking at a picked folder failed");
                    Err(FOLDER_NOT_LOOKED.to_owned())
                }
                Err(_) => {
                    tracing::warn!(request_id, "a picked folder was not found in time");
                    Err(FOLDER_TOO_SLOW.to_owned())
                }
            };
            let _ = events.send(Self::answer(request_id, folder)).await;
        });
    }
}

/// The list of actions the desk decides with, kept where it can be read
/// without waiting.
///
/// Whatever describes the actions to someone, or checks a change before
/// sending it, reads the list here, so it can never be working from a
/// different list than the desk that will decide.
#[derive(Clone)]
pub(crate) struct DeskCatalogue(Arc<Mutex<Arc<ActionCatalogue>>>);

impl DeskCatalogue {
    fn new(catalogue: Arc<ActionCatalogue>) -> Self {
        Self(Arc::new(Mutex::new(catalogue)))
    }

    fn now(&self) -> Arc<ActionCatalogue> {
        Arc::clone(&self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn put(&self, catalogue: Arc<ActionCatalogue>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = catalogue;
    }
}

/// What each workflow is called in the list, kept where it can be read without
/// waiting.
///
/// Asking the desk means waiting in its queue, and what names a workflow's
/// own chat is asked from a place that cannot wait. The desk writes the names
/// here whenever one of them became another one, so this is as new as the
/// desk's last look at them.
///
/// The second workflow of a name has a number in the list ([`order_rows`]).
/// The bell, a phone and a chat say the same one, or a person would answer for
/// the wrong workflow.
#[derive(Clone, Default)]
pub(crate) struct WorkflowTitles(Arc<Mutex<BTreeMap<WorkflowId, Named>>>);

struct Named {
    title: String,
    listed: String,
}

impl WorkflowTitles {
    pub(crate) fn of(&self, id: &WorkflowId) -> Option<String> {
        self.now().get(id).map(|named| named.listed.clone())
    }

    /// What to call a workflow whose title was `title` when a run of it was
    /// started: as the list does, unless it was renamed since.
    fn called(&self, id: &WorkflowId, title: &str) -> String {
        let names = self.now();
        let named = names.get(id).filter(|named| named.title == title);
        named.map_or_else(|| title.to_owned(), |named| named.listed.clone())
    }

    /// Takes the names of all of them: the number one has depends on the others.
    fn take(&self, rows: Vec<WorkflowRow>) {
        let named = rows.into_iter().map(|row| {
            let named = Named {
                title: row.title,
                listed: row.shown_as,
            };
            (row.id, named)
        });
        *self.now() = named.collect();
    }

    fn forget(&self) {
        self.now().clear();
    }

    fn now(&self) -> MutexGuard<'_, BTreeMap<WorkflowId, Named>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whom the desk tells what becomes of the workflows.
pub(crate) struct DeskTells {
    /// The window.
    pub(crate) events: Sender<Event>,
    /// Whoever ends the runs of one that was turned off.
    pub(crate) turned_off: Sender<(WorkflowId, TurnedOff)>,
    /// Skills, which gives each one that was put to use a shortcut.
    pub(crate) shortcuts: ShortcutLink,
}

impl WorkflowDesk {
    /// `files` looks at this computer's folders for a person who picks one.
    /// It is the same port the runner of the built-in actions is built with.
    /// `live` is what a workflow may use, as it is at any moment. `door` is
    /// shut while Sovra is locked or nobody is signed in.
    pub(crate) fn start(
        store: Option<Arc<dyn MemoryStore>>,
        artifacts: ArtifactRuntime,
        files: Option<Arc<dyn WorkflowFiles>>,
        live: LiveActions,
        door: WorkflowDoor,
        tells: DeskTells,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let DeskTells {
            events,
            turned_off,
            shortcuts,
        } = tells;
        let (letters, inbox) = async_channel::bounded(QUEUE);
        let messages = Letterbox {
            letters,
            door: door.clone(),
        };
        let folders = Folders {
            files,
            events: events.clone(),
            handle: handle.clone(),
            at_once: Arc::new(tokio::sync::Semaphore::new(FOLDERS_AT_ONCE)),
        };
        let titles = WorkflowTitles::default();
        let actions = live.now();
        let catalogue = DeskCatalogue::new(Arc::clone(&actions));
        let deleted = Arc::new(Notify::new());
        let turned = Arc::new(TurnedOnOrOff::default());
        let worker = Worker {
            turned_off,
            deleted: Arc::clone(&deleted),
            turned: Arc::clone(&turned),
            titles: titles.clone(),
            artifacts,
            records: store.map_or_else(|| Records::Session(BTreeMap::new()), Records::Store),
            events: events.clone(),
            live,
            catalogue: actions,
            shown_catalogue: catalogue.clone(),
            door,
            inside: None,
            too_late: false,
            known_by: None,
            entries: None,
            asked: Mutex::new(None),
            quiet: false,
            asker: Asker::Sovra,
            folders: folders.clone(),
            settling: BTreeMap::new(),
            shortcuts,
            read: BTreeMap::new(),
            names_in_doubt: true,
        };
        let task = handle.spawn(worker.run(inbox));
        Self {
            messages,
            events,
            titles,
            catalogue,
            folders,
            deleted,
            turned,
            task,
        }
    }

    /// What each workflow is called, readable without waiting.
    pub(crate) fn titles(&self) -> WorkflowTitles {
        self.titles.clone()
    }

    pub(crate) fn send(&self, command: DeskCommand) {
        // A folder is looked up at once, beside the queue: it touches no
        // workflow, and a slow disk must not hold up a save.
        let command = match command {
            DeskCommand::ResolveFolder {
                request_id,
                location,
            } => return self.folders.resolve(request_id, location),
            other => other,
        };
        let (id, request_id) = named_in(&command);
        if !self.messages.try_send(Message::Command(command)) {
            let _ = self.events.try_send(Event::WorkflowDesk(DeskEvent::Failed {
                id,
                request_id,
                kind: DeskFailure::NotDone,
                message: BUSY.into(),
            }));
        }
    }

    /// Deletes a saved item for the Artifacts page: by the desk's rules when
    /// it is a workflow, and as the library always has when it is not.
    pub(crate) fn delete_artifact(&self, id: String) {
        if !self.messages.try_send(Message::DeleteArtifact { id }) {
            let _ = self
                .events
                .try_send(Event::Artifacts(ArtifactEvent::Error(BUSY.into())));
        }
    }

    /// A way for other parts of the runtime to ask the desk and be answered.
    pub(crate) fn reader(&self) -> DeskReader {
        DeskReader {
            messages: self.messages.clone(),
            catalogue: self.catalogue.clone(),
            titles: self.titles.clone(),
            deleted: Arc::clone(&self.deleted),
            turned: Arc::clone(&self.turned),
            asker: Asker::Sovra,
        }
    }

    /// The desk for a person who is not at a screen of this window: on a
    /// paired phone. Whoever holds it acts as that person, so nothing that
    /// acts for Sovra's helper is ever given one.
    pub(crate) fn person(&self) -> PersonDesk {
        PersonDesk {
            reader: self.reader(),
        }
    }

    /// The way **Run** puts the workflow a person pressed it on to use. Only
    /// what runs workflows for a person is given one.
    pub(crate) fn run_door(&self) -> RunDoor {
        RunDoor {
            reader: self.reader(),
        }
    }

    /// Lets the change that is being saved finish, and what is queued behind
    /// it, then ends the worker.
    pub(crate) async fn stop(self) {
        self.messages.letters.close();
        let mut task = self.task;
        if tokio::time::timeout(STOP_WAIT, &mut task).await.is_err() {
            tracing::warn!("workflow changes were still being saved when Sovra stopped");
            task.abort();
        }
    }
}

/// Asks the desk from inside the runtime and waits for its answer. Every ask
/// goes through the desk's one queue, behind whatever is being saved.
///
/// Nothing here turns a workflow on, accepts a suggestion or deletes: the
/// helper's door is [`Self::ask`], which takes a [`HelperRequest`] and nothing
/// else, and the rest only read.
#[derive(Clone)]
pub(crate) struct DeskReader {
    messages: Letterbox,
    catalogue: DeskCatalogue,
    titles: WorkflowTitles,
    deleted: Arc<Notify>,
    turned: Arc<TurnedOnOrOff>,
    asker: Asker,
}

impl DeskReader {
    /// The same desk for the helper in one turn of a chat.
    pub(crate) fn for_turn(&self, turn: impl Into<TurnMark>) -> Self {
        Self {
            asker: Asker::Turn(turn.into()),
            ..self.clone()
        }
    }

    /// What to call the workflow `id`, whose title is or was `title`: as the list does,
    /// where the second of a name has a number.
    pub(crate) fn called(&self, id: &WorkflowId, title: &str) -> String {
        self.titles.called(id, title)
    }

    async fn asked<T>(
        &self,
        message: impl FnOnce(oneshot::Sender<T>) -> Message,
    ) -> Result<T, String> {
        let (reply, answer) = oneshot::channel();
        self.messages.send(message(reply)).await?;
        answer.await.map_err(|_| DESK_CLOSED.to_owned())
    }

    /// Does one of the things Sovra's helper may ask for, and says how it
    /// went: the workflow as it now is, the refusal with its reasons and fix,
    /// or that the change waits for the person.
    ///
    /// The screens are told of a change that was made, and of a suggestion
    /// that waits. They are not told of a refusal or a failure: the helper
    /// has it here, and the person did not ask.
    pub(crate) async fn ask(&self, request: HelperRequest) -> HelperAnswer {
        self.answered(request.into_command(), false).await
    }

    /// One workflow as it is now, read without telling the screens.
    ///
    /// [`Self::ask`] with `Open` answers the same and also sends `Opened`,
    /// which a screen takes as "this is the workflow that is open". Reading
    /// a workflow for the helper must not change what the person is looking
    /// at, so the helper reads with this. The answer is `Opened`, `Refused`
    /// or `Failed`.
    pub(crate) async fn read(&self, id: &WorkflowId) -> HelperAnswer {
        self.answered(DeskCommand::Open { id: id.clone() }, true)
            .await
    }

    /// Every workflow as a row, read without telling the screens. The answer
    /// is `Listed` or `Failed`.
    pub(crate) async fn list(&self) -> HelperAnswer {
        self.answered(DeskCommand::List, true).await
    }

    async fn answered(&self, command: DeskCommand, quiet: bool) -> HelperAnswer {
        let asked = self.asked(|reply| Message::Asked {
            command,
            quiet,
            asker: self.asker.clone(),
            reply,
        });
        match asked.await {
            Ok(event) => HelperAnswer::from_event(event),
            Err(message) => HelperAnswer::Failed {
                kind: DeskFailure::NotDone,
                message,
            },
        }
    }

    /// The list of actions the desk decides with, as it is now. It is read
    /// without waiting for the desk, and costs one count to hand out.
    pub(crate) fn catalogue(&self) -> Arc<ActionCatalogue> {
        self.catalogue.now()
    }

    /// Whether a workflow is on, and the version runs start with.
    pub(crate) async fn standing(&self, id: &WorkflowId) -> Result<WorkflowStanding, String> {
        self.asked(|reply| Message::Standing {
            id: id.clone(),
            reply,
        })
        .await?
    }

    /// The kept version of a workflow with this hash, when there is one.
    pub(crate) async fn version(
        &self,
        id: &WorkflowId,
        hash: DefinitionHash,
    ) -> Result<Option<Definition>, String> {
        self.asked(|reply| Message::Version {
            id: id.clone(),
            hash,
            reply,
        })
        .await?
    }

    /// Tells the desk that a try of a workflow ended, and how. The desk
    /// notes it when the workflow is still exactly what was tried, and tells
    /// the screens.
    ///
    /// `Ok` says the desk has dealt with it, whatever it made of it: a try
    /// of a workflow that has changed or been deleted since needs no note.
    /// An error says the note could not be read or saved, so it is worth
    /// telling the desk again.
    pub(crate) async fn tried(&self, id: &WorkflowId, tried: Tried) -> Result<(), String> {
        self.asked(|reply| Message::Tried {
            id: id.clone(),
            tried,
            reply,
        })
        .await?
    }

    /// The chat this workflow was built in or last run from, when there is one.
    /// It reads only the desk's record, so a run that talks a lot costs little.
    pub(crate) async fn home_chat(&self, id: &WorkflowId) -> Option<String> {
        let id = id.clone();
        self.asked(|reply| Message::HomeChat { id, reply })
            .await
            .ok()
            .flatten()
    }

    /// The group whose words this workflow can hold, and so what its runs write. An
    /// error says the desk cannot tell, as of one that was deleted while it ran.
    pub(crate) async fn holds(&self, id: &WorkflowId) -> Result<Option<FromGroup>, String> {
        let id = id.clone();
        self.asked(|reply| Message::FromGroup { id, reply }).await?
    }

    /// Which of these workflows a person turned off, where and when. One that
    /// is not on for any other reason, as one that is run by hand never is, is
    /// not among them, and neither is one the desk does not have. It needs only
    /// the desk's records, so it answers for a workflow whose saved file cannot
    /// be read too. An error says the desk could not read what it keeps, and so
    /// knows nothing of any.
    pub(crate) async fn off_among(
        &self,
        ids: BTreeSet<WorkflowId>,
    ) -> Result<BTreeMap<WorkflowId, TurnedOff>, String> {
        self.asked(|reply| Message::OffAmong { ids, reply }).await?
    }

    /// Which of these workflows a person deleted. Only one whose record says
    /// so and that is no longer here is among them, so a workflow that cannot
    /// be read, or that was never here, is not. An error says the desk could
    /// not read what it keeps, and so knows nothing of any.
    pub(crate) async fn deleted_among(
        &self,
        ids: BTreeSet<WorkflowId>,
    ) -> Result<BTreeSet<WorkflowId>, String> {
        self.asked(|reply| Message::DeletedAmong { ids, reply })
            .await?
    }

    /// Returns once a workflow was deleted since this last returned. There is
    /// one listener: what removes the history of its runs.
    pub(crate) async fn one_was_deleted(&self) {
        self.deleted.notified().await;
    }

    /// Which workflows are on, by the desk's records alone. What each of them
    /// is, [`Self::standing`] says one at a time, so that five hundred of them
    /// never keep a person's command waiting.
    pub(crate) async fn which_are_on(&self) -> Result<BTreeSet<WorkflowId>, String> {
        self.asked(|reply| Message::WhichAreOn { reply }).await?
    }

    /// Returns once a workflow was turned on or off, or deleted, since this
    /// last returned, and says which. There is one listener: what starts
    /// workflows at their time.
    pub(crate) async fn turned_on_or_off(&self) -> BTreeSet<WorkflowId> {
        loop {
            let turned = self.turned.take();
            if !turned.is_empty() {
                return turned;
            }
            self.turned.rung.notified().await;
        }
    }
}

/// Sends the desk a person's commands from inside the runtime, and waits for
/// the answer.
///
/// It takes any [`DeskCommand`], turning on, accepting and deleting included,
/// so it is a door of its own: [`DeskReader`], which the helper's tools hold,
/// neither holds one nor gives one away, and only [`WorkflowDesk::person`]
/// makes one.
#[derive(Clone)]
pub(crate) struct PersonDesk {
    reader: DeskReader,
}

impl PersonDesk {
    /// Does what the person asked and says how it went: the event that
    /// answers the command, whole. The screens are told of what it changed,
    /// as of any change. They are not told of a refusal or a failure: nobody
    /// at a screen asked.
    ///
    /// Finding a folder is not answered here ([`DeskCommand::ResolveFolder`]):
    /// its answer goes to the screens, under the number of the request.
    pub(crate) async fn carry_out(&self, command: DeskCommand) -> DeskEvent {
        let (id, request_id) = named_in(&command);
        let asked = self.reader.asked(|reply| Message::Asked {
            command,
            quiet: false,
            asker: Asker::Sovra,
            reply,
        });
        asked.await.unwrap_or_else(|message| DeskEvent::Failed {
            id,
            request_id,
            kind: DeskFailure::NotDone,
            message,
        })
    }
}

/// One press of **Run**, as the desk is told of it.
#[derive(Debug, Clone)]
pub(crate) struct PressedRun {
    pub(crate) workflow: WorkflowId,
    /// The workflow the person was looking at.
    pub(crate) seen: DefinitionHash,
    /// They were shown what is new in it, and said yes.
    pub(crate) agreed: bool,
    /// They chose to run now a workflow that starts by itself at a time.
    pub(crate) scheduled_too: bool,
    /// The chat they pressed it in.
    pub(crate) chat: Option<String>,
    pub(crate) by: PersonAt,
}

/// Puts the workflow a person pressed **Run** on to use, so that the run
/// starts with exactly what they saw.
///
/// It is a door of its own and a narrow one: it takes a press of **Run** and
/// nothing else, so what runs workflows cannot turn one on, accept a change or
/// delete. [`DeskReader`], which the helper's tools hold, neither holds one nor
/// gives one away, and only [`WorkflowDesk::run_door`] makes one.
#[derive(Clone)]
pub(crate) struct RunDoor {
    reader: DeskReader,
}

impl RunDoor {
    /// How the workflow stands once it is in use as the person saw it, or why
    /// nothing is run yet. The screens are told when this changed it.
    pub(crate) async fn pressed(&self, press: PressedRun) -> Result<WorkflowStanding, NotYet> {
        self.reader
            .asked(|reply| Message::Pressed { press, reply })
            .await
            .unwrap_or_else(|message| Err(NotYet::plain(WhyNot::NotNow, message)))
    }
}

/// Where the driver finds the version of a workflow a run keeps to: among the
/// versions the desk keeps, by hash. A run that started before the latest
/// turn-on finds its own, older version here.
///
/// A version never changes once kept, so the last few asked for stay at hand
/// and a run that is read often does not queue at the desk each time.
pub(crate) struct DeskDefinitions {
    desk: DeskReader,
    at_hand: Mutex<VecDeque<(WorkflowId, DefinitionHash, Arc<Definition>)>>,
}

impl DeskDefinitions {
    pub(crate) fn new(desk: DeskReader) -> Self {
        Self {
            desk,
            at_hand: Mutex::new(VecDeque::new()),
        }
    }
}

#[async_trait]
impl DefinitionSource for DeskDefinitions {
    async fn definition(
        &self,
        workflow: &WorkflowId,
        hash: DefinitionHash,
    ) -> Result<Option<Arc<Definition>>, WorkflowError> {
        let found = self
            .at_hand
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(id, kept, _)| id == workflow && *kept == hash)
            .map(|(_, _, definition)| Arc::clone(definition));
        if found.is_some() {
            return Ok(found);
        }
        let Some(definition) = self
            .desk
            .version(workflow, hash)
            .await
            .map_err(WorkflowError::Unavailable)?
        else {
            return Ok(None);
        };
        let definition = Arc::new(definition);
        let mut at_hand = self.at_hand.lock().unwrap_or_else(PoisonError::into_inner);
        if at_hand.len() >= VERSIONS_AT_HAND {
            at_hand.pop_front();
        }
        at_hand.push_back((workflow.clone(), hash, Arc::clone(&definition)));
        Ok(Some(definition))
    }

    async fn deleted_among(
        &self,
        workflows: BTreeSet<WorkflowId>,
    ) -> Result<BTreeSet<WorkflowId>, WorkflowError> {
        self.desk
            .deleted_among(workflows)
            .await
            .map_err(WorkflowError::Unavailable)
    }

    async fn one_was_deleted(&self) {
        self.desk.one_was_deleted().await;
    }
}

/// The workflow and the request a command names, for an answer that has
/// nothing else to say which command it is about.
fn named_in(command: &DeskCommand) -> (Option<WorkflowId>, Option<u64>) {
    match command {
        // A folder's own event answers for it, under its number.
        DeskCommand::List | DeskCommand::ResolveFolder { .. } => (None, None),
        DeskCommand::CreateDraft { request_id, .. } => (None, Some(*request_id)),
        DeskCommand::Open { id }
        | DeskCommand::ApplyEdits { id, .. }
        | DeskCommand::AcceptProposal { id, .. }
        | DeskCommand::DeclineProposal { id, .. }
        | DeskCommand::Undo { id }
        | DeskCommand::Redo { id }
        | DeskCommand::KeepVersion { id }
        | DeskCommand::RestoreVersion { id, .. }
        | DeskCommand::TurnOn { id, .. }
        | DeskCommand::PutToUse { id, .. }
        | DeskCommand::TurnOff { id, .. }
        | DeskCommand::LetTryRead { id, .. }
        | DeskCommand::Delete { id, .. } => (Some(id.clone()), None),
    }
}

/// Where the desk's own records are kept.
enum Records {
    Store(Arc<dyn MemoryStore>),
    /// No storage was given: kept for this run, as the artifact library is.
    Session(BTreeMap<String, String>),
}

impl Records {
    async fn read(&self, id: &str) -> Result<Option<String>, String> {
        match self {
            Self::Store(store) => store
                .record(DESK_RECORD, id)
                .await
                .map_err(|error| error.to_string()),
            Self::Session(kept) => Ok(kept.get(id).cloned()),
        }
    }

    async fn write(&mut self, id: &WorkflowId, record: &DeskRecord) -> Result<(), String> {
        let row = record.row(id)?;
        match self {
            Self::Session(kept) => {
                kept.insert(row.id, row.record_json);
                Ok(())
            }
            Self::Store(store) => {
                let Err(error) = store
                    .save_record(&row, row.revision.saturating_sub(1))
                    .await
                else {
                    return Ok(());
                };
                // The write may have landed and only its answer been lost.
                match store.record(DESK_RECORD, &row.id).await {
                    Ok(Some(saved)) if saved == row.record_json => Ok(()),
                    Ok(_) | Err(_) => Err(error.to_string()),
                }
            }
        }
    }
}

/// A change of the person's whose command does not say where they were: an
/// undo, a redo. Nothing is written down about the place.
const HERE: (Proposer, &PersonAt) = (Proposer::Person, &PersonAt::ThisComputer);

/// What the desk holds in memory about one workflow. The workflow itself is
/// read from the artifact library each time, so there is one copy of it.
struct Entry {
    record: DeskRecord,
    /// For **Undo** and **Redo** in this run. Never saved.
    history: EditHistory,
    /// The waiting suggestions, worked out against the workflow as it is.
    proposals: Vec<Proposal>,
    row: WorkflowRow,
    /// The group whose words it can hold, as its saved artifact says.
    from_group: Option<FromGroup>,
    /// A step of it used a connected app, at some time since Sovra started. What
    /// that app offers can change under it, and under a way back.
    uses_an_app: bool,
}

/// Why a command did nothing.
#[derive(Clone)]
enum Stop {
    /// The answer is no, with the reasons. Not a fault.
    Refused(Box<DeskRefusal>),
    /// The desk does not have the workflow, or not any more.
    Gone,
    /// Something could not be read or saved.
    Failed(String),
}

impl Stop {
    fn failed(message: &str) -> Self {
        Self::Failed(message.to_owned())
    }

    fn refused(asked: Asked, reason: &str) -> Self {
        Self::no(DeskRefusal::plain(asked, Proposer::Person, reason))
    }

    fn no(refusal: DeskRefusal) -> Self {
        Self::Refused(Box::new(refusal))
    }

    /// Why, as one line, for a caller that is not a screen.
    fn words(self) -> String {
        match self {
            Self::Refused(refusal) => refusal.words(),
            Self::Gone => GONE.to_owned(),
            Self::Failed(message) => message,
        }
    }

    /// What the screens, and whoever asked, are told.
    fn event(self, id: Option<WorkflowId>, request_id: Option<u64>) -> DeskEvent {
        let (kind, message) = match self {
            Self::Refused(refusal) => {
                return DeskEvent::Refused {
                    id,
                    request_id,
                    refusal: *refusal,
                };
            }
            Self::Gone => (DeskFailure::Gone, GONE.to_owned()),
            Self::Failed(message) => (DeskFailure::NotDone, message),
        };
        DeskEvent::Failed {
            id,
            request_id,
            kind,
            message,
        }
    }
}

/// Whether a step of `workflow` uses a connected app.
fn uses_an_app(workflow: &Definition) -> bool {
    workflow
        .actions()
        .into_iter()
        .any(|action| connected_tool(action).is_some())
}

/// A change that has been saved.
struct Committed {
    artifact: Artifact,
    definition: Definition,
    widened: Vec<Widening>,
    /// Suggestions the change left without a place, each with the reason.
    gone: Vec<(ProposalId, String)>,
}

struct Worker {
    artifacts: ArtifactRuntime,
    records: Records,
    events: Sender<Event>,
    /// What a workflow may use, as it is at any moment.
    live: LiveActions,
    /// The same, as this desk last took it up. A way back made under one
    /// list of actions is not trusted under another (see
    /// [`Self::follow_catalogue`]).
    catalogue: Arc<ActionCatalogue>,
    door: WorkflowDoor,
    /// Held for as long as anything of a workflow is kept here.
    inside: Option<Inside>,
    /// What is being answered was asked after the door had shut.
    too_late: bool,
    /// Until when the desk waits to learn whether anybody is signed in. All
    /// that is asked meanwhile waits together, not one after the other.
    known_by: Option<tokio::time::Instant>,
    /// `None` until the saved workflows have been read.
    entries: Option<BTreeMap<WorkflowId, Entry>>,
    /// Who inside Sovra is waiting to hear how the command being handled
    /// went. They are handed the first event it sends.
    asked: Mutex<Option<oneshot::Sender<DeskEvent>>>,
    /// Told each workflow that is turned off, where and when it was done, so
    /// whatever runs workflows stops its runs. The desk knows nothing of what
    /// listens.
    turned_off: Sender<(WorkflowId, TurnedOff)>,
    /// Told that a workflow was deleted, so whatever keeps the history of its
    /// runs lets go of it.
    deleted: Arc<Notify>,
    /// Told each workflow that was turned on or off, or deleted, so whatever
    /// starts workflows at their time plans again.
    turned: Arc<TurnedOnOrOff>,
    /// Each workflow's title, written whenever the desk reads the workflow.
    titles: WorkflowTitles,
    /// The list of actions in `catalogue`, where others read it.
    shown_catalogue: DeskCatalogue,
    /// Whether the command being answered is a quiet read, whose answer the
    /// screens are not told.
    quiet: bool,
    /// Who asked for the command being answered.
    asker: Asker,
    folders: Folders,
    /// The workflows that are on and were changed with nothing new to the
    /// person in it, and when each goes live if nobody changes it any more.
    settling: BTreeMap<WorkflowId, tokio::time::Instant>,
    shortcuts: ShortcutLink,
    /// What each version in use says of itself, for its shortcut.
    read: BTreeMap<WorkflowId, shortcuts::Read>,
    /// Something a shortcut is made of may have changed since the skills were
    /// last told. Most messages only read, or change what no shortcut shows.
    names_in_doubt: bool,
}

impl Worker {
    async fn run(mut self, inbox: Receiver<Letter>) {
        loop {
            let settles = self.settling.values().min().copied();
            let letter = tokio::select! {
                letter = inbox.recv() => match letter {
                    Ok(letter) => letter,
                    Err(_) => return,
                },
                () = self.door.shut(), if self.inside.is_some() => {
                    self.put_away(&inbox).await;
                    continue;
                }
                () = self.shortcuts.others_taken() => {
                    self.names_in_doubt = true;
                    self.follow_the_list().await;
                    self.name_shortcuts().await;
                    continue;
                }
                () = self.live.changed() => {
                    self.follow_the_list().await;
                    self.name_shortcuts().await;
                    continue;
                }
                () = at(settles) => {
                    self.follow_the_list().await;
                    self.let_go_live().await;
                    self.name_shortcuts().await;
                    continue;
                }
            };
            self.take(letter).await;
        }
    }

    /// The door has shut: does what was asked for before it did, and forgets
    /// everything it knows of any workflow. It is read again when it is next
    /// asked for and the door is open. What a person could take back with
    /// **Undo** goes with it, as when Sovra closes.
    async fn put_away(&mut self, inbox: &Receiver<Letter>) {
        for _ in 0..inbox.len() {
            let Ok(letter) = inbox.try_recv() else { break };
            self.take(letter).await;
        }
        self.entries = None;
        self.settling.clear();
        self.read.clear();
        self.titles.forget();
        self.names_in_doubt = true;
        self.inside = None;
        tracing::info!(why = ?self.door.why_shut(), "workflows were put away");
    }

    async fn take(&mut self, letter: Letter) {
        self.follow_the_list().await;
        self.too_late = letter.too_late;
        match letter.message {
            Message::Command(command) => self.answer(command).await,
            Message::Asked {
                command,
                quiet,
                asker,
                reply,
            } => {
                *self.asked.lock().unwrap_or_else(PoisonError::into_inner) = Some(reply);
                // Only what reads may be quiet: a change the screens
                // were not told of would leave them showing what is no
                // longer so.
                self.quiet =
                    quiet && matches!(command, DeskCommand::List | DeskCommand::Open { .. });
                self.asker = asker;
                self.answer(command).await;
                (self.quiet, self.asker) = (false, Asker::Sovra);
                // A command that sent nothing leaves its asker to hear
                // that the desk had no answer, not to wait for the next
                // command's.
                self.asked
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
            }
            Message::DeleteArtifact { id } => self.delete_artifact(id).await,
            Message::Standing { id, reply } => {
                let _ = reply.send(self.standing(&id).await);
            }
            Message::Version { id, hash, reply } => {
                let _ = reply.send(self.version(&id, hash).await);
            }
            Message::HomeChat { id, reply } => {
                let home = match self.load().await {
                    Ok(()) => self.entry(&id).ok(),
                    Err(_) => None,
                };
                let _ = reply.send(home.and_then(|entry| entry.record.home_chat.clone()));
            }
            Message::FromGroup { id, reply } => {
                let from = match self.load().await {
                    Ok(()) => {
                        (self.entry(&id).map(|entry| entry.from_group)).map_err(|_| GONE.to_owned())
                    }
                    Err(_) => Err(COULD_NOT_OPEN.to_owned()),
                };
                let _ = reply.send(from);
            }
            Message::Pressed { press, reply } => {
                let _ = reply.send(self.pressed(press).await);
            }
            Message::OffAmong { ids, reply } => {
                let _ = reply.send(self.off_among(ids).await);
            }
            Message::DeletedAmong { ids, reply } => {
                let _ = reply.send(self.deleted_among(ids).await);
            }
            Message::WhichAreOn { reply } => {
                let _ = reply.send(self.which_are_on().await);
            }
            Message::Tried { id, tried, reply } => {
                let _ = reply.send(self.tried(&id, tried).await.map_err(Stop::words));
            }
        }
        self.too_late = false;
        // Whatever was turned on, off, renamed or deleted has its answer by now.
        self.name_shortcuts().await;
    }

    /// Handles one command and says how it went.
    async fn answer(&mut self, command: DeskCommand) {
        let (id, request_id) = named_in(&command);
        if let Err(stop) = self.act(command).await {
            self.emit(stop.event(id, request_id)).await;
        }
    }

    /// Notes a try that ended, when the workflow is still what was tried,
    /// and tells the screens. A try of a workflow that has changed since
    /// says nothing about the workflow as it is now, and is not noted.
    async fn tried(&mut self, id: &WorkflowId, tried: Tried) -> Result<(), Stop> {
        self.load().await?;
        // Deleted while it was being tried: there is nothing to note.
        if self.entry(id).is_err() {
            return Ok(());
        }
        let (artifact, working) = self.working(id).await?;
        if working.hash() != tried.hash {
            return Ok(());
        }
        let mut record = self.entry(id)?.record.clone();
        if !record.note_try(tried) {
            return Ok(());
        }
        self.write_record(id, record).await?;
        let seen = self.view(&artifact, &working)?;
        self.emit(DeskEvent::Tried { view: seen }).await;
        Ok(())
    }

    /// Whether a workflow is on, and the version runs start with. For a
    /// workflow that is on, a version in use that cannot be trusted is an
    /// error, and never answered with the working copy.
    async fn standing(&mut self, id: &WorkflowId) -> Result<WorkflowStanding, String> {
        self.load().await.map_err(Stop::words)?;
        let entry = self.entry(id).map_err(Stop::words)?;
        let (on, title, record) = (
            entry.record.on,
            entry.row.title.clone(),
            entry.record.clone(),
        );
        let title = self.titles.called(id, &title);
        let artifact = self.saved(id).await.map_err(Stop::words)?;
        let in_use = match version_in_use(id, &record, &artifact.versions) {
            Ok(in_use) => in_use,
            Err(problem) if on => {
                tracing::warn!(workflow = %id, "the version in use cannot be trusted");
                return Err(problem);
            }
            // Nothing starts it by itself. That its last version is in doubt
            // is said when someone tries to turn it on or run it.
            Err(_) => None,
        };
        Ok(WorkflowStanding {
            id: id.clone(),
            title,
            on,
            on_since: record.starts_since(),
            turned_off: record.turned_off,
            in_use,
            home_chat: record.home_chat,
        })
    }

    async fn version(
        &mut self,
        id: &WorkflowId,
        hash: DefinitionHash,
    ) -> Result<Option<Definition>, String> {
        self.load().await.map_err(Stop::words)?;
        if self.entry(id).is_err() {
            return Ok(None);
        }
        let Ok(artifact) = self.saved(id).await else {
            return Ok(None);
        };
        Ok(version_with_hash(id, &artifact.versions, hash))
    }

    async fn off_among(
        &mut self,
        ids: BTreeSet<WorkflowId>,
    ) -> Result<BTreeMap<WorkflowId, TurnedOff>, String> {
        self.load().await.map_err(Stop::words)?;
        let mut off = BTreeMap::new();
        for id in ids {
            let Ok(entry) = self.entry(&id) else {
                continue;
            };
            if let Some(turned_off) = entry.record.turned_off.clone()
                && !entry.record.on
            {
                off.insert(id, turned_off);
            }
        }
        Ok(off)
    }

    async fn deleted_among(
        &mut self,
        ids: BTreeSet<WorkflowId>,
    ) -> Result<BTreeSet<WorkflowId>, String> {
        self.load().await.map_err(Stop::words)?;
        let mut deleted = BTreeSet::new();
        for id in ids {
            if self.entry(&id).is_ok() {
                continue;
            }
            let json = self.records.read(id.as_str()).await.map_err(|error| {
                tracing::warn!(workflow = %id, %error, "a workflow's record could not be read");
                COULD_NOT_OPEN.to_owned()
            })?;
            let says_so = json
                .and_then(|json| DeskRecord::from_json(&json).ok())
                .is_some_and(|record| record.deleted.is_some());
            if says_so {
                deleted.insert(id);
            }
        }
        Ok(deleted)
    }

    async fn which_are_on(&mut self) -> Result<BTreeSet<WorkflowId>, String> {
        self.load().await.map_err(Stop::words)?;
        Ok(self
            .entries
            .iter()
            .flat_map(BTreeMap::iter)
            .filter(|(_, entry)| entry.record.on)
            .map(|(id, _)| id.clone())
            .collect())
    }

    /// The saved artifact of a workflow, read now.
    async fn saved(&self, id: &WorkflowId) -> Result<Artifact, Stop> {
        self.artifacts
            .get(id.as_str())
            .await
            .filter(|found| found.kind == ArtifactKind::Workflow)
            .ok_or(Stop::Gone)
    }

    /// Takes up the list of actions as it is now, and looks again at every
    /// workflow it can matter to.
    async fn follow_the_list(&mut self) {
        if self.follow_catalogue() {
            self.check_again().await;
        }
    }

    /// Takes up the list of actions as it is now, and says whether it is
    /// another one. Every way back stays: it is made only in exactly the
    /// workflow it was made for, and what comes of it is read, checked and
    /// said with the list as it is then.
    fn follow_catalogue(&mut self) -> bool {
        let now = self.live.now();
        // The very same list, as it is at nearly every message, needs no
        // reading to know that it is the same.
        if Arc::ptr_eq(&now, &self.catalogue) || now == self.catalogue {
            return false;
        }
        self.catalogue = now;
        self.shown_catalogue.put(Arc::clone(&self.catalogue));
        self.read.clear();
        self.names_in_doubt = true;
        true
    }

    /// Looks again at the workflows that use a connected app, or that may be
    /// about to, and tells the screens how each stands now. Workflows nobody
    /// has asked for yet are read with the new list when somebody does.
    async fn check_again(&mut self) {
        let among: Vec<WorkflowId> = self
            .entries
            .iter()
            .flat_map(BTreeMap::iter)
            .filter(|(_, entry)| entry.uses_an_app || !entry.proposals.is_empty())
            .map(|(id, _)| id.clone())
            .collect();
        for id in among {
            let Ok((artifact, working)) = self.working(&id).await else {
                continue;
            };
            self.sync_proposals(&id, &working).await;
            if let Ok(view) = self.view(&artifact, &working) {
                self.emit(DeskEvent::CheckedAgain { view }).await;
            }
        }
    }

    async fn emit(&self, event: DeskEvent) {
        let asked = self
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // What was asked from inside Sovra and came to nothing is the
        // asker's to hear: it changed nothing a screen shows, and a person
        // who did not ask must not be shown a refusal as if it were theirs.
        let askers_alone = self.quiet
            || (asked.is_some()
                && matches!(event, DeskEvent::Refused { .. } | DeskEvent::Failed { .. }));
        if let Some(reply) = asked {
            let _ = reply.send(event.clone());
        }
        if askers_alone {
            return;
        }
        let _ = self.events.send(Event::WorkflowDesk(event)).await;
    }

    async fn act(&mut self, command: DeskCommand) -> Result<(), Stop> {
        self.load().await?;
        match command {
            DeskCommand::List => {
                let mut workflows = self.rows();
                workflows.retain(|row| self.may_be_read(&row.id));
                self.emit(DeskEvent::Listed { workflows }).await;
                Ok(())
            }
            DeskCommand::Open { id } => {
                let (artifact, working) = self.working(&id).await?;
                self.check_may_be_read(&id)?;
                let view = self.view(&artifact, &working)?;
                self.emit(DeskEvent::Opened { view }).await;
                Ok(())
            }
            DeskCommand::CreateDraft {
                request_id,
                title,
                description,
                by,
                chat,
            } => {
                self.create(request_id, &title, &description, by, chat)
                    .await
            }
            DeskCommand::ApplyEdits {
                id,
                edits,
                by,
                from,
            } => self.edit(&id, edits, by, &from).await,
            DeskCommand::AcceptProposal {
                id,
                proposal,
                seen,
                by,
            } => self.accept(&id, proposal, seen, &by).await,
            DeskCommand::DeclineProposal { id, proposal } => self.decline(&id, proposal).await,
            DeskCommand::Undo { id } => self.undo(&id).await,
            DeskCommand::Redo { id } => self.redo(&id).await,
            DeskCommand::KeepVersion { id } => self.keep_version(&id).await,
            DeskCommand::RestoreVersion { id, version } => self.restore(&id, version).await,
            DeskCommand::TurnOn {
                id,
                seen,
                agreed,
                by,
            } => self.turn_on(&id, seen, agreed, by).await,
            DeskCommand::PutToUse {
                id,
                seen,
                agreed,
                chat,
                by,
            } => self.put_to_use(&id, seen, agreed, chat, by).await,
            DeskCommand::TurnOff { id, by } => self.turn_off(&id, by).await,
            DeskCommand::LetTryRead { id, seen } => self.let_try_read(&id, seen).await,
            DeskCommand::Delete { id, by } => self.delete(&id, Some(by)).await,
            // The handle answers this beside the queue. One that came
            // through the queue all the same is answered the same way.
            DeskCommand::ResolveFolder {
                request_id,
                location,
            } => {
                self.folders.resolve(request_id, location);
                Ok(())
            }
        }
    }

    // -----------------------------------------------------------------------
    // Reading
    // -----------------------------------------------------------------------

    /// Reads the saved workflows once. A failed read is tried again by the
    /// next command, so a store that was busy is not taken for an empty one.
    ///
    /// Nothing is read while the door is shut. This is the one way to anything
    /// that is saved of a workflow, so whoever asks is told why instead: a
    /// screen, a phone, the helper in a chat and whatever runs workflows.
    async fn load(&mut self) -> Result<(), Stop> {
        self.go_in()
            .await
            .map_err(|why| Stop::failed(why.words()))?;
        if self.entries.is_some() {
            return Ok(());
        }
        // A suggestion that uses a connected app would be taken for one that
        // no longer fits, and be thrown away, before that app is known.
        self.live.read(APPS_WAIT).await;
        self.follow_catalogue();
        let saved = self.artifacts.workflows().await.map_err(|error| {
            tracing::warn!(%error, "saved workflows could not be listed");
            Stop::failed(COULD_NOT_OPEN)
        })?;
        let mut entries = BTreeMap::new();
        let mut kept = Vec::new();
        let mut not_ours = 0_usize;
        for artifact in saved {
            let json = self.records.read(&artifact.id).await.map_err(|error| {
                tracing::warn!(%error, "a workflow's record could not be read");
                Stop::failed(COULD_NOT_OPEN)
            })?;
            // Only the desk writes these records, so an artifact without one
            // was not made here and is not treated as a workflow.
            let Some(json) = json else {
                not_ours += 1;
                continue;
            };
            let record = match DeskRecord::from_json(&json) {
                // It is still here, so a delete that was begun was not done.
                Ok(mut record) => {
                    record.deleted = None;
                    record
                }
                Err(error) => {
                    tracing::warn!(workflow = %artifact.id, %error, "a workflow's record is unreadable");
                    not_ours += 1;
                    continue;
                }
            };
            entries.insert(
                WorkflowId::new(artifact.id.clone()),
                Entry {
                    row: unread_row(&artifact, &record, None),
                    from_group: artifact.source.from_group(),
                    record,
                    history: EditHistory::default(),
                    proposals: Vec::new(),
                    uses_an_app: false,
                },
            );
            kept.push(artifact);
        }
        tracing::info!(workflows = entries.len(), not_ours, "saved workflows read");
        self.entries = Some(entries);
        // The saved titles serve until the workflows themselves are read.
        self.name_all();
        for artifact in kept {
            let id = WorkflowId::new(artifact.id.clone());
            self.is_not_on_by_hand(&id, &artifact).await;
            match read_working(&id, &artifact) {
                Ok(working) => {
                    self.sync_proposals(&id, &working).await;
                    let _ = self.view(&artifact, &working);
                }
                Err(problem) => {
                    if let Ok(entry) = self.entry(&id) {
                        entry.row.problem = Some(problem);
                    }
                }
            }
        }
        Ok(())
    }

    async fn go_in(&mut self) -> Result<(), WhyWaiting> {
        if self.too_late
            && let Some(why) = self.door.why_shut()
        {
            return Err(why);
        }
        if self.inside.is_none() {
            let by = *self
                .known_by
                .get_or_insert_with(|| tokio::time::Instant::now() + SIGN_IN_WAIT);
            let inside = self.door.enter_once_known(by).await;
            // Whoever comes after a wait in vain is not kept waiting again.
            if !matches!(inside, Err(WhyWaiting::StartingUp)) {
                self.known_by = None;
            }
            self.inside = Some(inside?);
        }
        Ok(())
    }

    fn entry(&mut self, id: &WorkflowId) -> Result<&mut Entry, Stop> {
        self.entries
            .as_mut()
            .and_then(|entries| entries.get_mut(id))
            .ok_or(Stop::Gone)
    }

    fn rows(&self) -> Vec<WorkflowRow> {
        let mut rows: Vec<WorkflowRow> = self
            .entries
            .iter()
            .flat_map(BTreeMap::values)
            .map(|entry| entry.row.clone())
            .collect();
        order_rows(&mut rows);
        rows
    }

    /// Names every workflow as the list does. For after one was made, renamed or
    /// deleted: that can give another one its number.
    fn name_all(&self) {
        self.titles.take(self.rows());
    }

    /// Whether whoever asks may read this workflow.
    fn may_be_read(&self, id: &WorkflowId) -> bool {
        self.why_not_read(id).is_none()
    }

    /// What to tell a helper that may not read this workflow.
    fn why_not_read(&self, id: &WorkflowId) -> Option<String> {
        let Asker::Turn(turn) = &self.asker else {
            return None;
        };
        let mark = (self.entries.as_ref()?).get(id)?.from_group;
        (!turn.may_read(mark)).then(|| turn.left_out([mark]).unwrap_or_default())
    }

    fn check_may_be_read(&self, id: &WorkflowId) -> Result<(), Stop> {
        self.why_not_read(id).map_or(Ok(()), |why| {
            let left_out = DeskRefusal::plain(Asked::Edit, Proposer::Helper, &why);
            Err(Stop::no(left_out))
        })
    }

    /// Saves, before the helper's change of a workflow, which group's words it can hold
    /// from then on.
    async fn marked(&mut self, id: &WorkflowId, artifact: Artifact) -> Result<Artifact, Stop> {
        self.check_may_be_read(id)?;
        let Asker::Turn(turn) = &self.asker else {
            return Ok(artifact);
        };
        // It was read just now, so the mark of this turn is of what it held as well.
        let mark = turn.holds();
        if mark == artifact.source.from_group() {
            return Ok(artifact);
        }
        let artifact = self
            .change_artifact(id, &artifact.content, |artifact| {
                artifact.source.mark_from(mark);
            })
            .await?;
        self.entry(id)?.from_group = mark;
        Ok(artifact)
    }

    /// The saved artifact of a workflow and its working copy, read now.
    async fn working(&mut self, id: &WorkflowId) -> Result<(Artifact, Definition), Stop> {
        self.entry(id)?;
        let artifact = self.saved(id).await?;
        let working = read_working(id, &artifact).map_err(Stop::Failed)?;
        Ok((artifact, working))
    }

    /// What a screen shows about this workflow now. The list row is brought
    /// up to date on the way.
    fn view(
        &mut self,
        artifact: &Artifact,
        working: &Definition,
    ) -> Result<Box<WorkflowView>, Stop> {
        let zone = crate::user_zone();
        let entry = self
            .entries
            .as_mut()
            .and_then(|entries| entries.get_mut(&working.id))
            .ok_or(Stop::Gone)?;
        let mut seen = view(
            &ViewParts {
                definition: working,
                record: &entry.record,
                versions: &artifact.versions,
                proposals: &entry.proposals,
                can_undo: entry.history.can_undo(),
                can_redo: entry.history.can_redo(),
                created_at: artifact.created_at,
                updated_at: artifact.updated_at,
                now: crate::now(),
            },
            &self.catalogue,
            &zone,
        );
        seen.from_group = entry.from_group;
        // Its name runs it as it is now.
        self.names_in_doubt |= entry.record.in_use.is_some() && entry.row.hash != Some(seen.hash);
        let renamed = entry.row.title != seen.definition.title;
        entry.row = WorkflowRow::of(&seen);
        if seen.goes_live_by_itself() {
            self.settling
                .entry(seen.id.clone())
                .or_insert_with(|| tokio::time::Instant::now() + SETTLES_AFTER);
        } else {
            self.settling.remove(&seen.id);
        }
        entry.uses_an_app |= uses_an_app(working);
        if renamed {
            self.name_all();
        }
        Ok(Box::new(seen))
    }

    // -----------------------------------------------------------------------
    // Writing
    // -----------------------------------------------------------------------

    /// Saves the desk's record for a workflow, then takes it as current.
    async fn write_record(&mut self, id: &WorkflowId, mut record: DeskRecord) -> Result<(), Stop> {
        record.revision = self.entry(id)?.record.revision.saturating_add(1);
        self.records.write(id, &record).await.map_err(|error| {
            tracing::warn!(workflow = %id, %error, "a workflow's record could not be saved");
            Stop::failed(NOT_SAVED)
        })?;
        let entry = self.entry(id)?;
        let turned = entry.record.on != record.on || entry.record.in_use != record.in_use;
        let named = entry.record.shortcuts != record.shortcuts;
        entry.record = record;
        if turned {
            self.turned.note(id);
        }
        self.names_in_doubt |= turned || named;
        Ok(())
    }

    /// Changes the saved artifact, and waits for the write. It is refused
    /// when the working copy is not the one the change was worked out from.
    async fn change_artifact(
        &self,
        id: &WorkflowId,
        before: &str,
        change: impl FnOnce(&mut Artifact) + Send,
    ) -> Result<Artifact, Stop> {
        self.artifacts
            .update(id.as_str(), |artifact| {
                if artifact.content != before {
                    return Err("the working copy is not the one this change was made for".into());
                }
                change(artifact);
                Ok(())
            })
            .await
            .map_err(|error| {
                tracing::warn!(workflow = %id, %error, "a workflow could not be saved");
                Stop::failed(NOT_SAVED)
            })
    }

    /// Saves an accepted change as the working copy. `remember` holds the
    /// edits when the change is one **Undo** should be able to take back.
    async fn commit(
        &mut self,
        id: &WorkflowId,
        before: &Artifact,
        applied: Applied,
        (by, from): (Proposer, &PersonAt),
        remember: Option<Vec<Edit>>,
        settled: Option<ProposalId>,
    ) -> Result<Committed, Stop> {
        let Applied {
            definition,
            reverse,
            widens,
            report: _,
        } = applied;
        let text = saved_text(&definition).map_err(|error| {
            tracing::warn!(workflow = %id, %error, "a workflow could not be written down");
            Stop::failed(NOT_SAVED)
        })?;
        // Who changed it is saved before the change. If Sovra closes between
        // the two, a kept version names someone who changed nothing, which is
        // better than leaving out someone who did.
        let mut record = self.entry(id)?.record.clone();
        // A try of the workflow as it was says nothing about what it is
        // about to become, so it goes with the change.
        let another = record.keep_try_only_of(definition.hash());
        let changed = record.note_change(by, from);
        if changed || another {
            self.write_record(id, record).await?;
        }
        let at = crate::now();
        let bytes = text.len();
        let artifact = self
            .change_artifact(id, &before.content, |artifact| {
                put_working(artifact, text, &definition.title, at);
            })
            .await?;
        // It is still being changed, so it does not go live yet.
        self.settling.remove(id);
        if let Some(edits) = remember {
            self.entry(id)?.history.record(edits, reverse);
        }
        // An accepted suggestion comes off the list once its change is saved.
        // If Sovra closes in between, it is found not to fit any more the
        // next time it is read, and taken away then.
        if let Some(proposal) = settled {
            let mut record = self.entry(id)?.record.clone();
            record.take_proposal(proposal);
            // A failure here is logged by `write_record`; the change stands.
            let _ = self.write_record(id, record).await;
        }
        let mut gone = self.sync_proposals(id, &definition).await;
        gone.retain(|(proposal, _)| Some(*proposal) != settled);
        tracing::debug!(workflow = %id, bytes, "workflow saved");
        Ok(Committed {
            artifact,
            definition,
            widened: widens,
            gone,
        })
    }

    /// Works out every waiting suggestion against the workflow as it is now.
    /// One the workflow no longer has a place for is taken away, and returned
    /// with the reason.
    async fn sync_proposals(
        &mut self,
        id: &WorkflowId,
        working: &Definition,
    ) -> Vec<(ProposalId, String)> {
        let zone = crate::user_zone();
        let Some(entry) = self
            .entries
            .as_mut()
            .and_then(|entries| entries.get_mut(id))
        else {
            return Vec::new();
        };
        let mut fits = Vec::new();
        let mut gone = Vec::new();
        for stored in &entry.record.proposals {
            match evaluate_proposal(stored, working, &self.catalogue, &zone) {
                Ok(proposal) => fits.push(proposal),
                Err(refusal) => gone.push((stored.id, refusal.to_string())),
            }
        }
        entry.proposals = fits;
        if gone.is_empty() {
            return gone;
        }
        let mut record = entry.record.clone();
        for (proposal, _) in &gone {
            record.take_proposal(*proposal);
        }
        // When this cannot be saved the suggestions stay in the record, are
        // not shown, and are taken away at the next change.
        match self.write_record(id, record).await {
            Ok(()) => gone,
            Err(_) => Vec::new(),
        }
    }

    async fn tell_gone(&self, seen: &WorkflowView, gone: Vec<(ProposalId, String)>) {
        for (proposal, reason) in gone {
            self.emit(DeskEvent::ProposalSettled {
                view: Box::new(seen.clone()),
                proposal,
                outcome: Settled::NoLongerFits { reason },
            })
            .await;
        }
    }

    async fn tell_changed(
        &mut self,
        done: Committed,
        change: ChangeKind,
        by: Proposer,
    ) -> Result<(), Stop> {
        let seen = self.view(&done.artifact, &done.definition)?;
        self.emit(DeskEvent::Changed {
            view: seen.clone(),
            change,
            by,
            widened: done.widened,
        })
        .await;
        self.tell_gone(&seen, done.gone).await;
        Ok(())
    }

    /// What the working copy can do that the newest kept version could not;
    /// for the first version, what it can do that an empty workflow cannot.
    fn widened_since_last_version(&self, artifact: &Artifact, working: &Definition) -> Vec<String> {
        let before = artifact
            .versions
            .last()
            .and_then(|kept| Definition::from_json(&kept.content).ok())
            .unwrap_or_else(|| Definition::draft(working.id.clone(), ""));
        widened_words(&before, working, &self.catalogue)
    }

    /// Keeps the working copy as a version, unless a version already holds
    /// exactly this text. The note goes into `record`, which the caller
    /// saves. Gives back the artifact as it is saved and the version's number.
    async fn keep(
        &mut self,
        id: &WorkflowId,
        artifact: Artifact,
        working: &Definition,
        record: &mut DeskRecord,
        why: KeptWhy,
    ) -> Result<(Artifact, u32), Stop> {
        if let Some(version) = kept_as(&artifact) {
            return Ok((artifact, version));
        }
        let version =
            u32::try_from(artifact.versions.len()).map_err(|_| Stop::failed(NOT_SAVED))?;
        let widened = self.widened_since_last_version(&artifact, working);
        let at = crate::now();
        let saved = self
            .change_artifact(id, &artifact.content, |artifact| {
                artifact.versions.push(ArtifactVersion {
                    content: artifact.content.clone(),
                    saved_at: at,
                });
            })
            .await?;
        record.note_version(version, at, working.hash(), widened, why);
        tracing::debug!(workflow = %id, version, "workflow version kept");
        Ok((saved, version))
    }

    /// Keeps what a person made as a version when `by` is the helper and is
    /// about to change it ([`DeskRecord::keeps_before`]). Gives back the
    /// artifact as it is saved. When it cannot be kept the change is not made.
    async fn keep_before(
        &mut self,
        id: &WorkflowId,
        artifact: Artifact,
        working: &Definition,
        by: Proposer,
    ) -> Result<Artifact, Stop> {
        let mut record = self.entry(id)?.record.clone();
        if !record.keeps_before(by, working) {
            return Ok(artifact);
        }
        let (artifact, _) = self
            .keep(id, artifact, working, &mut record, KeptWhy::BeforeHelper)
            .await?;
        // Also when a version held exactly this already and none was added:
        // what the person made is kept, and what comes next is the helper's.
        record.start_afresh();
        self.write_record(id, record).await?;
        Ok(artifact)
    }

    // -----------------------------------------------------------------------
    // The commands
    // -----------------------------------------------------------------------

    async fn create(
        &mut self,
        request_id: u64,
        title: &str,
        description: &str,
        by: Proposer,
        chat: Option<String>,
    ) -> Result<(), Stop> {
        if self.entries.as_ref().map_or(0, BTreeMap::len) >= MAX_WORKFLOWS {
            return Err(Stop::no(
                DeskRefusal::plain(
                    Asked::Create,
                    by,
                    format!(
                        "You already keep {MAX_WORKFLOWS} workflows, which is the most Sovra keeps."
                    ),
                )
                .with_fix("Delete one you no longer use, then make the new one."),
            ));
        }
        let (name, at) = self.artifacts.new_id();
        let id = WorkflowId::new(name.clone());
        let draft = Definition::draft(id.clone(), UNTITLED);
        // The name and description go through the checked edits like any
        // other change, so the checker reads them before anything is saved.
        let words = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
        let rename = Edit::Rename {
            title: words(title),
            description: words(description),
        };
        let definition = apply_edits(&draft, &[rename], &self.catalogue)
            .map_err(|refusal| Stop::no(DeskRefusal::from_core(Asked::Create, by, refusal)))?
            .definition;
        let text = saved_text(&definition).map_err(|_| Stop::failed(NOT_SAVED))?;
        // The record first: an artifact is a workflow only when it has one,
        // so a workflow never exists without its "off".
        let mut record = DeskRecord::made_in(chat);
        record.note_change(by, &PersonAt::ThisComputer);
        record.revision = 1;
        self.records.write(&id, &record).await.map_err(|error| {
            tracing::warn!(workflow = %id, %error, "a new workflow's record could not be saved");
            Stop::failed(NOT_SAVED)
        })?;
        let artifact = self
            .artifacts
            .save_workflow(
                name,
                at,
                ArtifactDraft {
                    title: definition.title.clone(),
                    kind: ArtifactKind::Workflow,
                    language: "json".into(),
                    content: text,
                    source: ArtifactSource {
                        author: match by {
                            Proposer::Person => String::new(),
                            Proposer::Helper => "Sovra".into(),
                        },
                        from_group: match &self.asker {
                            Asker::Turn(turn) => turn.holds().map(Box::new),
                            Asker::Sovra => None,
                        },
                        ..ArtifactSource::default()
                    },
                },
            )
            .await
            .map_err(|error| {
                tracing::warn!(workflow = %id, %error, "a new workflow could not be saved");
                Stop::failed(NOT_SAVED)
            })?;
        if let Some(entries) = &mut self.entries {
            entries.insert(
                id.clone(),
                Entry {
                    row: unread_row(&artifact, &record, None),
                    from_group: artifact.source.from_group(),
                    record,
                    history: EditHistory::default(),
                    proposals: Vec::new(),
                    uses_an_app: false,
                },
            );
        }
        self.name_all();
        tracing::info!(workflow = %id, "workflow made");
        let seen = self.view(&artifact, &definition)?;
        self.emit(DeskEvent::Created {
            request_id,
            by,
            view: seen,
        })
        .await;
        Ok(())
    }

    async fn edit(
        &mut self,
        id: &WorkflowId,
        edits: Vec<Edit>,
        by: Proposer,
        from: &PersonAt,
    ) -> Result<(), Stop> {
        let (artifact, working) = self.working(id).await?;
        self.check_may_be_read(id)?;
        let entry = self.entry(id)?;
        let (on, waiting) = (entry.record.on, entry.proposals.len());
        match decide(&working, &edits, by, on, waiting, &self.catalogue) {
            Decision::Refuse(refusal) => Err(Stop::no(refusal)),
            Decision::Apply(applied) => {
                // Only here: in an undo, a version brought back and a suggestion
                // that is accepted, the person types nothing.
                if by == Proposer::Person {
                    let mut record = self.entry(id)?.record.clone();
                    let agreed = version_in_use(id, &record, &artifact.versions)
                        .ok()
                        .flatten()
                        .map(|version| version.definition);
                    let both = (&working, &applied.definition);
                    if record.note_words_typed(&edits, both, agreed.as_ref()) {
                        self.write_record(id, record).await?;
                    }
                }
                let artifact = self.marked(id, artifact).await?;
                let artifact = self.keep_before(id, artifact, &working, by).await?;
                let done = self
                    .commit(id, &artifact, *applied, (by, from), Some(edits), None)
                    .await?;
                self.tell_changed(done, ChangeKind::Edited, by).await
            }
            // Nothing is changed. The edits are kept for the person to say
            // yes or no to.
            Decision::Wait(_) => {
                let artifact = self.marked(id, artifact).await?;
                let mut record = self.entry(id)?.record.clone();
                let proposal = record.add_proposal(edits, crate::now());
                self.write_record(id, record).await?;
                self.sync_proposals(id, &working).await;
                let seen = self.view(&artifact, &working)?;
                self.emit(DeskEvent::ProposalWaiting {
                    view: seen,
                    proposal,
                })
                .await;
                Ok(())
            }
        }
    }

    async fn accept(
        &mut self,
        id: &WorkflowId,
        proposal: ProposalId,
        seen: DefinitionHash,
        by: &PersonAt,
    ) -> Result<(), Stop> {
        let (artifact, working) = self.working(id).await?;
        let stored = self
            .entry(id)?
            .record
            .proposals
            .iter()
            .find(|stored| stored.id == proposal)
            .cloned()
            .ok_or_else(|| {
                Stop::refused(
                    Asked::AcceptProposal,
                    "That suggestion is no longer waiting.",
                )
            })?;
        // What a suggestion does is what it does to the workflow it was read
        // beside. On another one it may do more, or something else.
        if working.hash() != seen {
            return Err(Stop::refused(Asked::AcceptProposal, CHANGED_WHILE_READING));
        }
        let applied = apply_edits(&working, &stored.edits, &self.catalogue).map_err(|refusal| {
            Stop::no(DeskRefusal::from_core(
                Asked::AcceptProposal,
                Proposer::Person,
                refusal,
            ))
        })?;
        // Live as it is, or about to be, with nothing new to the person in it.
        let was_live = {
            let now = self.view(&artifact, &working)?;
            now.on && (!now.changes_not_in_use || now.goes_live_by_itself())
        };
        // The helper proposed it and the person said yes, so the version it
        // ends up in names the helper.
        let artifact = self
            .keep_before(id, artifact, &working, Proposer::Helper)
            .await?;
        let done = self
            .commit(
                id,
                &artifact,
                applied,
                (Proposer::Helper, by),
                Some(stored.edits),
                Some(proposal),
            )
            .await?;
        // What a suggestion would let the workflow do stands beside **Keep**,
        // against the workflow as it was. When that was what starts by itself,
        // the yes is a yes to all that is new, and there is nothing more to
        // ask. When it was not, what is new to the person is more than they
        // were shown here, and it waits for **Make it live**.
        let ready = check(&done.definition, &self.catalogue)
            .errors()
            .next()
            .is_none();
        let seen = if was_live && ready {
            self.go_live(id, done.artifact, &done.definition, Live::here(by.clone()))
                .await?
        } else {
            self.view(&done.artifact, &done.definition)?
        };
        self.emit(DeskEvent::ProposalSettled {
            view: seen.clone(),
            proposal,
            outcome: Settled::Accepted,
        })
        .await;
        self.tell_gone(&seen, done.gone).await;
        Ok(())
    }

    async fn decline(&mut self, id: &WorkflowId, proposal: ProposalId) -> Result<(), Stop> {
        let (artifact, working) = self.working(id).await?;
        let mut record = self.entry(id)?.record.clone();
        if record.take_proposal(proposal).is_none() {
            return Err(Stop::refused(
                Asked::DeclineProposal,
                "That suggestion is no longer waiting.",
            ));
        }
        self.write_record(id, record).await?;
        self.sync_proposals(id, &working).await;
        let seen = self.view(&artifact, &working)?;
        self.emit(DeskEvent::ProposalSettled {
            view: seen,
            proposal,
            outcome: Settled::Declined,
        })
        .await;
        Ok(())
    }

    async fn undo(&mut self, id: &WorkflowId) -> Result<(), Stop> {
        let (artifact, working) = self.working(id).await?;
        let entry = self.entry(id)?;
        let history = entry.history.clone();
        let Some(reverse) = entry.history.undo() else {
            return Err(Stop::refused(Asked::Undo, "There is nothing to undo."));
        };
        let outcome = match apply_reverse(&working, &reverse, &self.catalogue) {
            Ok(applied) => self.commit(id, &artifact, applied, HERE, None, None).await,
            Err(refusal) => Err(Stop::no(DeskRefusal::from_core(
                Asked::Undo,
                Proposer::Person,
                refusal,
            ))),
        };
        match outcome {
            Ok(done) => {
                self.tell_changed(done, ChangeKind::Undone, Proposer::Person)
                    .await
            }
            Err(stop) => {
                // Nothing was taken back, so it can still be.
                self.entry(id)?.history = history;
                Err(stop)
            }
        }
    }

    async fn redo(&mut self, id: &WorkflowId) -> Result<(), Stop> {
        let (artifact, working) = self.working(id).await?;
        let entry = self.entry(id)?;
        let history = entry.history.clone();
        let Some(edits) = entry.history.redo() else {
            return Err(Stop::refused(Asked::Redo, "There is nothing to redo."));
        };
        // The person presses Redo, so it is the person's change: it is made
        // even when it lets the workflow do more, and says so.
        let outcome = match apply_edits(&working, &edits, &self.catalogue) {
            Ok(applied) => self.commit(id, &artifact, applied, HERE, None, None).await,
            Err(refusal) => Err(Stop::no(DeskRefusal::from_core(
                Asked::Redo,
                Proposer::Person,
                refusal,
            ))),
        };
        match outcome {
            Ok(done) => {
                self.tell_changed(done, ChangeKind::Redone, Proposer::Person)
                    .await
            }
            Err(stop) => {
                self.entry(id)?.history = history;
                Err(stop)
            }
        }
    }

    async fn keep_version(&mut self, id: &WorkflowId) -> Result<(), Stop> {
        let (artifact, working) = self.working(id).await?;
        let mut record = self.entry(id)?.record.clone();
        let (artifact, version) = self
            .keep(id, artifact, &working, &mut record, KeptWhy::Asked)
            .await?;
        if record != self.entry(id)?.record {
            self.write_record(id, record).await?;
        }
        let seen = self.view(&artifact, &working)?;
        self.emit(DeskEvent::Changed {
            view: seen,
            change: ChangeKind::VersionKept { version },
            by: Proposer::Person,
            widened: Vec::new(),
        })
        .await;
        Ok(())
    }

    async fn restore(&mut self, id: &WorkflowId, version: u32) -> Result<(), Stop> {
        let (artifact, working) = self.working(id).await?;
        let kept = usize::try_from(version)
            .ok()
            .and_then(|index| artifact.versions.get(index))
            .ok_or_else(|| {
                Stop::refused(Asked::RestoreVersion, "That version is no longer here.")
            })?;
        let restored = Definition::from_json(&kept.content)
            .ok()
            .filter(|restored| restored.id == *id)
            .ok_or_else(|| {
                Stop::refused(
                    Asked::RestoreVersion,
                    "That version cannot be read by this Sovra, so it was not brought back.",
                )
            })?;
        let change = ChangeKind::Restored { version };
        if kept.content == artifact.content {
            let seen = self.view(&artifact, &working)?;
            self.emit(DeskEvent::Changed {
                view: seen,
                change,
                by: Proposer::Person,
                widened: Vec::new(),
            })
            .await;
            return Ok(());
        }
        // The working copy is kept first when no version holds it, so
        // bringing a version back can itself be taken back by restoring.
        let keep_first = kept_as(&artifact).is_none();
        let kept_number =
            u32::try_from(artifact.versions.len()).map_err(|_| Stop::failed(NOT_SAVED))?;
        let widened_before = self.widened_since_last_version(&artifact, &working);
        let text = kept.content.clone();
        let at = crate::now();
        let saved = self
            .change_artifact(id, &artifact.content, |artifact| {
                if keep_first {
                    artifact.versions.push(ArtifactVersion {
                        content: artifact.content.clone(),
                        saved_at: at,
                    });
                }
                put_working(artifact, text, &restored.title, at);
            })
            .await?;
        self.settling.remove(id);
        // The ways back were made for the workflow as it was.
        self.entry(id)?.history.clear();
        let mut record = self.entry(id)?.record.clone();
        if keep_first {
            record.note_version(
                kept_number,
                at,
                working.hash(),
                widened_before,
                KeptWhy::BeforeRestore,
            );
        }
        record.note_change(Proposer::Person, &PersonAt::ThisComputer);
        record.keep_try_only_of(restored.hash());
        let noted = self.write_record(id, record).await;
        let gone = self.sync_proposals(id, &restored).await;
        let widened = widenings(&working, &restored, &self.catalogue);
        tracing::debug!(workflow = %id, version, "workflow version brought back");
        let seen = self.view(&saved, &restored)?;
        self.emit(DeskEvent::Changed {
            view: seen.clone(),
            change,
            by: Proposer::Person,
            widened,
        })
        .await;
        self.tell_gone(&seen, gone).await;
        noted
    }

    /// The switch.
    async fn turn_on(
        &mut self,
        id: &WorkflowId,
        seen: DefinitionHash,
        agreed: bool,
        by: PersonAt,
    ) -> Result<(), Stop> {
        let (artifact, working) = self.working(id).await?;
        if !starts_by_itself(&working) {
            return Err(Stop::refused(Asked::TurnOn, RUNS_WHEN_PRESSED));
        }
        let waiting = self.entry(id)?.proposals.len();
        self.may_go_live(Asked::TurnOn, &artifact, &working, seen, agreed, waiting)?;
        let live = Live {
            by,
            switch: true,
            chat: None,
        };
        let seen = self.go_live(id, artifact, &working, live).await?;
        self.emit(DeskEvent::TurnedOn { view: seen }).await;
        Ok(())
    }

    /// **Make it live**, and what a press of **Run** does before it runs.
    async fn put_to_use(
        &mut self,
        id: &WorkflowId,
        seen: DefinitionHash,
        agreed: bool,
        chat: Option<String>,
        by: PersonAt,
    ) -> Result<(), Stop> {
        let (artifact, working) = self.working(id).await?;
        // A suggestion that waits is about another workflow than this one, and
        // is no reason not to use this one.
        self.may_go_live(Asked::PutToUse, &artifact, &working, seen, agreed, 0)?;
        let live = Live {
            by,
            switch: false,
            chat,
        };
        let seen = self.go_live(id, artifact, &working, live).await?;
        self.emit(DeskEvent::PutToUse { view: seen }).await;
        Ok(())
    }

    /// Whether `working` may be put to use for a person who was looking at
    /// `seen`. Refused with everything that stands in the way, and else with
    /// what is new to them unless they `agreed` to it.
    fn may_go_live(
        &mut self,
        asked: Asked,
        artifact: &Artifact,
        working: &Definition,
        seen: DefinitionHash,
        agreed: bool,
        proposals_waiting: usize,
    ) -> Result<(), Stop> {
        let now = self.view(artifact, working)?;
        let blockers = turn_on_blockers(&TurnOnFacts {
            report: &now.report,
            proposals_waiting,
            working: working.hash(),
            seen: Some(seen),
        });
        if !blockers.is_empty() {
            let mut steps: Vec<StepId> = Vec::new();
            let found = now.report.errors();
            for step in found.filter_map(|finding| finding.step.as_ref()) {
                if !steps.contains(step) {
                    steps.push(step.clone());
                }
            }
            return Err(Stop::no(DeskRefusal {
                asked,
                by: Proposer::Person,
                reasons: blockers.into_iter().map(|reason| reason.text).collect(),
                fix: None,
                steps,
                edit: None,
                kind: None,
                new_to_agree: None,
            }));
        }
        match now.new_to_agree {
            Some(new) if !agreed => Err(Stop::no(DeskRefusal::until_agreed(asked, new))),
            Some(_) | None => Ok(()),
        }
    }

    /// Puts the workflow as it is now to use: it is kept as a version, and
    /// runs start with that version from here on. Everything that had to be
    /// asked was asked.
    async fn go_live(
        &mut self,
        id: &WorkflowId,
        artifact: Artifact,
        working: &Definition,
        live: Live,
    ) -> Result<Box<WorkflowView>, Stop> {
        let mut record = self.entry(id)?.record.clone();
        let before = version_in_use(id, &record, &artifact.versions)
            .ok()
            .flatten()
            .map(|version| version.definition);
        // The version goes into the artifact before the record says it is in
        // use, so what is in use can always be found.
        let (artifact, version) = self
            .keep(id, artifact, working, &mut record, KeptWhy::TurnedOn)
            .await?;
        let hash = working.hash();
        // In use as exactly this already: who put it to use, and when, stay
        // as they are.
        let already = (record.on || !live.switch)
            && record
                .in_use
                .as_ref()
                .is_some_and(|in_use| in_use.hash == hash && in_use.version == version);
        if !already {
            let in_use = InUse {
                hash,
                version,
                by: live.by,
                at: crate::now(),
            };
            record.put_to_use(in_use, before.as_ref(), working, live.switch);
        }
        if live.chat.is_some() {
            record.home_chat = live.chat;
        }
        if record != self.entry(id)?.record {
            let on = record.on;
            self.write_record(id, record).await?;
            tracing::info!(workflow = %id, version, on, "workflow put to use");
        }
        self.view(&artifact, working)
    }

    /// Puts each change to use that nobody has touched for a while and that
    /// holds nothing new to the person ([`WorkflowView::goes_live_by_itself`]).
    async fn let_go_live(&mut self) {
        let now = tokio::time::Instant::now();
        let due: Vec<WorkflowId> = self
            .settling
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(id, _)| id.clone())
            .collect();
        for id in due {
            self.settling.remove(&id);
            match self.settled(&id).await {
                Ok(Some(seen)) => self.emit(DeskEvent::PutToUse { view: seen }).await,
                Ok(None) => {}
                Err(stop) => {
                    let why = stop.words();
                    tracing::warn!(workflow = %id, why, "a change could not go live; trying again");
                    self.settling.insert(id, now + SETTLES_AGAIN_AFTER);
                }
            }
        }
    }

    async fn settled(&mut self, id: &WorkflowId) -> Result<Option<Box<WorkflowView>>, Stop> {
        let (artifact, working) = match self.working(id).await {
            Err(Stop::Gone) => return Ok(None),
            read => read?,
        };
        // Judged again as things are now.
        if !self.view(&artifact, &working)?.goes_live_by_itself() {
            return Ok(None);
        }
        // Nobody presses anything here. The yes it goes live by is the one the
        // person gave to the version before it, and that was given there.
        let by = self
            .entry(id)?
            .record
            .in_use
            .as_ref()
            .map_or(PersonAt::ThisComputer, |in_use| in_use.by.clone());
        self.go_live(id, artifact, &working, Live::here(by))
            .await
            .map(Some)
    }

    /// One press of **Run**: puts what the person was looking at to use, when
    /// it is not already, and says how the workflow then stands.
    async fn pressed(&mut self, press: PressedRun) -> Result<WorkflowStanding, NotYet> {
        let not_yet = |stop: Stop| {
            let kind = match &stop {
                Stop::Gone => WhyNot::Gone,
                Stop::Refused(_) | Stop::Failed(_) => WhyNot::NotNow,
            };
            NotYet::plain(kind, stop.words())
        };
        self.load().await.map_err(not_yet)?;
        let id = press.workflow.clone();
        let record = self.entry(&id).map_err(not_yet)?.record.clone();
        let artifact = self.saved(&id).await.map_err(not_yet)?;
        let working = read_working(&id, &artifact)
            .map_err(Stop::Failed)
            .map_err(not_yet)?;
        if working.hash() != press.seen {
            return Err(NotYet::plain(WhyNot::Changed, CHANGED_BEFORE_THE_RUN));
        }
        let in_use = version_in_use(&id, &record, &artifact.versions)
            .ok()
            .flatten()
            .filter(|version| version.in_use.hash == press.seen);
        let mut facts = RunFacts {
            definition: &working,
            report: None,
            new_to_agree: None,
            agreed: press.agreed,
            scheduled_too: press.scheduled_too,
        };
        let told = if in_use.is_some() {
            // Nothing was changed since it was last put to use.
            may_run_now(&facts)?;
            if press.chat.is_none() || press.chat == record.home_chat {
                None
            } else {
                let mut record = record;
                record.home_chat = press.chat;
                self.write_record(&id, record).await.map_err(not_yet)?;
                self.view(&artifact, &working).ok()
            }
            .map(|view| DeskEvent::CheckedAgain { view })
        } else {
            let seen = self.view(&artifact, &working).map_err(not_yet)?;
            facts.report = Some(&seen.report);
            facts.new_to_agree = seen.new_to_agree.as_ref();
            may_run_now(&facts)?;
            let live = Live {
                by: press.by,
                switch: false,
                chat: press.chat,
            };
            let view = self.go_live(&id, artifact, &working, live).await;
            Some(DeskEvent::PutToUse {
                view: view.map_err(not_yet)?,
            })
        };
        if let Some(event) = told {
            self.emit(event).await;
        }
        self.standing(&id)
            .await
            .map_err(|why| NotYet::plain(WhyNot::NotNow, why))
    }

    /// Takes "on" away from a workflow that is run by hand: a Sovra from
    /// before kept every workflow that could be run as on. When that cannot be
    /// saved it is done again at the next start, and nothing starts it
    /// meanwhile: it has no time to start at.
    async fn is_not_on_by_hand(&mut self, id: &WorkflowId, artifact: &Artifact) {
        let Ok(entry) = self.entry(id) else {
            return;
        };
        let mut record = entry.record.clone();
        if !record.on {
            return;
        }
        if let Ok(Some(version)) = version_in_use(id, &record, &artifact.versions)
            && record.is_not_on_by_hand(&version.definition)
        {
            let _ = self.write_record(id, record).await;
        }
    }

    /// The person says yes to what a test run of the workflow does, as they saw
    /// it.
    async fn let_try_read(&mut self, id: &WorkflowId, seen: DefinitionHash) -> Result<(), Stop> {
        let (artifact, working) = self.working(id).await?;
        if working.hash() != seen {
            return Err(Stop::refused(Asked::LetTryRead, CHANGED_WHILE_READING));
        }
        let mut record = self.entry(id)?.record.clone();
        let agreed = version_in_use(id, &record, &artifact.versions)
            .ok()
            .flatten()
            .map(|version| version.definition);
        if record.let_try_read(&working, agreed.as_ref(), &self.catalogue) {
            self.write_record(id, record).await?;
            tracing::info!(workflow = %id, "a test run may start");
        }
        let seen = self.view(&artifact, &working)?;
        self.emit(DeskEvent::TryAllowed { view: seen }).await;
        Ok(())
    }

    /// Turning off needs only the record, so it works for a workflow whose
    /// saved file cannot be read.
    async fn turn_off(&mut self, id: &WorkflowId, by: PersonAt) -> Result<(), Stop> {
        let mut record = self.entry(id)?.record.clone();
        let at = crate::now();
        if record.on {
            record.turn_off(by.clone(), at);
            self.write_record(id, record).await?;
            tracing::info!(workflow = %id, "workflow turned off");
        }
        // Said every time, also for one that was off already: a run that
        // slipped in must not outlive the person's "off".
        let _ = self.turned_off.try_send((id.clone(), TurnedOff { by, at }));
        if let Ok((artifact, working)) = self.working(id).await {
            let seen = self.view(&artifact, &working)?;
            self.emit(DeskEvent::TurnedOff { view: seen }).await;
        } else {
            let entry = self.entry(id)?;
            entry.row.on = false;
            entry.row.changes_not_in_use = false;
            entry.row.waits_to_go_live = false;
            let workflows = self.rows();
            self.emit(DeskEvent::Listed { workflows }).await;
        }
        Ok(())
    }

    /// Deletes a workflow that is off. `by` is `None` when the command does
    /// not say where it was done, as the Artifacts page's does not.
    async fn delete(&mut self, id: &WorkflowId, by: Option<PersonAt>) -> Result<(), Stop> {
        if self.entry(id)?.record.on {
            return Err(Stop::no(
                DeskRefusal::plain(
                    Asked::Delete,
                    Proposer::Person,
                    "This workflow is on, and a workflow that is on is not deleted.",
                )
                .with_fix("Turn it off first."),
            ));
        }
        // The record stays behind the deleted workflow and says where that was
        // done. It is written first: the history of the workflow's runs goes
        // by it, so a Sovra that closes straight after the delete still knows
        // when it next starts whose history is to go. One that closes before
        // the delete has deleted nothing, and the note then says nothing
        // about a workflow that is still here.
        let mut record = self.entry(id)?.record.clone();
        record.deleted = Some(Deleted {
            by,
            at: crate::now(),
        });
        self.write_record(id, record)
            .await
            .map_err(|_| Stop::failed(NOT_DELETED))?;
        // The library's own delete: it is soft, and it tells the Artifacts page.
        self.artifacts.delete(id.as_str()).await;
        if self.artifacts.get(id.as_str()).await.is_some() {
            let mut record = self.entry(id)?.record.clone();
            record.deleted = None;
            let _ = self.write_record(id, record).await;
            return Err(Stop::failed(NOT_DELETED));
        }
        if let Some(entries) = &mut self.entries {
            entries.remove(id);
        }
        self.settling.remove(id);
        self.names_in_doubt = true;
        self.name_all();
        self.deleted.notify_one();
        self.turned.note(id);
        tracing::info!(workflow = %id, "workflow deleted");
        self.emit(DeskEvent::Deleted { id: id.clone() }).await;
        Ok(())
    }

    /// **Delete** on the Artifacts page. The answer goes to that page too.
    async fn delete_artifact(&mut self, id: String) {
        let is_workflow = self
            .artifacts
            .get(&id)
            .await
            .is_some_and(|found| found.kind == ArtifactKind::Workflow);
        if !is_workflow {
            self.artifacts.delete(&id).await;
            return;
        }
        let workflow = WorkflowId::new(id.clone());
        let outcome = match self.load().await {
            Ok(()) if self.entry(&workflow).is_ok() => self.delete(&workflow, None).await,
            // Not one of the desk's: there is nothing here to turn off.
            Ok(()) => {
                self.artifacts.delete(&id).await;
                return;
            }
            Err(stop) => Err(stop),
        };
        let Err(stop) = outcome else {
            return;
        };
        let words = stop.clone().words();
        self.emit(stop.event(Some(workflow), None)).await;
        let _ = self
            .events
            .send(Event::Artifacts(ArtifactEvent::Error(words)))
            .await;
    }
}

/// Where a workflow was turned off, as its runs are told: at this computer
/// when nobody wrote it down.
pub(crate) fn turned_off_at(turned_off: Option<&TurnedOff>) -> PersonAt {
    turned_off.map_or(PersonAt::ThisComputer, |turned_off| turned_off.by.clone())
}

/// Returns at this moment, and never when there is none.
async fn at(moment: Option<tokio::time::Instant>) {
    match moment {
        Some(moment) => tokio::time::sleep_until(moment).await,
        None => std::future::pending().await,
    }
}

/// How a version is put to use.
struct Live {
    by: PersonAt,
    /// The person switched it on with it.
    switch: bool,
    /// The chat they did it in, which is where it talks from now on.
    chat: Option<String>,
}

impl Live {
    /// Nothing else changes with it.
    const fn here(by: PersonAt) -> Self {
        Self {
            by,
            switch: false,
            chat: None,
        }
    }
}

/// The working copy a saved artifact holds, or why it cannot be opened.
fn read_working(id: &WorkflowId, artifact: &Artifact) -> Result<Definition, String> {
    let working = Definition::from_json(&artifact.content)
        .map_err(|error| format!("This workflow cannot be opened. {error}"))?;
    if working.id != *id {
        return Err(
            "This workflow cannot be opened: its saved file belongs to another workflow."
                .to_owned(),
        );
    }
    Ok(working)
}

/// The number of the kept version that holds exactly the working copy.
fn kept_as(artifact: &Artifact) -> Option<u32> {
    artifact
        .versions
        .iter()
        .rposition(|kept| kept.content == artifact.content)
        .and_then(|index| u32::try_from(index).ok())
}

/// Makes `text` the working copy. The time always moves on, so two saves in
/// one millisecond still read as two.
fn put_working(artifact: &mut Artifact, text: String, title: &str, at: Timestamp) {
    artifact.content = text;
    artifact.title = clean_title(title, ArtifactKind::Workflow);
    artifact.updated_at = at.max(Timestamp(artifact.updated_at.0.saturating_add(1)));
}

/// The list row for a workflow whose saved file has not been read, or cannot
/// be: what the artifact and the record say by themselves.
fn unread_row(artifact: &Artifact, record: &DeskRecord, problem: Option<String>) -> WorkflowRow {
    WorkflowRow {
        id: WorkflowId::new(artifact.id.clone()),
        title: artifact.title.clone(),
        shown_as: artifact.title.clone(),
        on: record.on,
        hash: None,
        when: None,
        put_to_use: record.in_use.is_some(),
        steps: None,
        glance: Vec::new(),
        changes_not_in_use: false,
        waits_to_go_live: false,
        proposal_waiting: !record.proposals.is_empty(),
        next: None,
        created_at: artifact.created_at,
        updated_at: artifact.updated_at,
        problem,
    }
}

#[cfg(test)]
mod tests {
    use sovra_core::workflows::{
        ActionName, DoStep, Input, SequenceRef, SetTime, Slot, StartTime, Step, Value, WaitFor,
        WaitStep, When, builtin_actions, shared_builtin_actions,
    };

    use super::*;

    /// A desk with nothing behind it but memory, the events it sends, and the
    /// artifact library it keeps workflows in.
    struct Fixture {
        desk: WorkflowDesk,
        door: WorkflowDoor,
        events: Receiver<Event>,
        artifacts: ArtifactRuntime,
        _folder: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            let (sender, events) = async_channel::unbounded();
            let artifacts = ArtifactRuntime::new(None, sender.clone(), folder.path().into(), None);
            let (turned_off, _nobody_listens) = async_channel::unbounded();
            let door = WorkflowDoor::open();
            let desk = WorkflowDesk::start(
                None,
                artifacts.clone(),
                None,
                LiveActions::fixed(builtin_actions()),
                door.clone(),
                DeskTells {
                    events: sender,
                    turned_off,
                    shortcuts: ShortcutLink::pair().1,
                },
                &tokio::runtime::Handle::current(),
            );
            Self {
                desk,
                door,
                events,
                artifacts,
                _folder: folder,
            }
        }

        /// The next event the desk sent to the screens.
        async fn told(&self) -> DeskEvent {
            loop {
                let event = tokio::time::timeout(Duration::from_secs(10), self.events.recv())
                    .await
                    .expect("the desk answers")
                    .expect("the desk is running");
                if let Event::WorkflowDesk(event) = event {
                    return event;
                }
            }
        }

        /// The person does something, and the screens are told how it went.
        async fn person(&self, command: DeskCommand) -> DeskEvent {
            self.desk.send(command);
            self.told().await
        }

        /// The desk for a person on a paired phone.
        fn phone(&self) -> PersonDesk {
            self.desk.person()
        }

        /// Turns it on, saying yes to whatever is new in it.
        async fn turn_on(&self, view: &WorkflowView) -> Box<WorkflowView> {
            match self
                .person(DeskCommand::TurnOn {
                    id: view.id.clone(),
                    seen: view.hash,
                    by: PersonAt::ThisComputer,
                    agreed: true,
                })
                .await
            {
                DeskEvent::TurnedOn { view } => view,
                other => panic!("turned on: {other:?}"),
            }
        }
    }

    fn say(name: &str) -> Edit {
        Edit::AddStep {
            at: Slot::new(SequenceRef::Top, 0),
            step: Step::Do(DoStep {
                id: StepId::from(name),
                action: ActionName::from("chat.say"),
                connection: None,
                inputs: [("text".to_owned(), Input::Value(Value::text("Hello")))].into(),
            }),
        }
    }

    /// A step that does something outside Sovra, which a person is asked about.
    fn moves(name: &str) -> Edit {
        let text = |of: &str, is: &str| (of.to_owned(), Input::Value(Value::text(is)));
        Edit::AddStep {
            at: Slot::new(SequenceRef::Top, 0),
            step: Step::Do(DoStep {
                id: StepId::from(name),
                action: ActionName::from("files.move"),
                connection: None,
                inputs: [
                    text("file", "a.pdf"),
                    text("from", "/home/sam/Invoices"),
                    text("into", "/home/sam/Paid"),
                ]
                .into(),
            }),
        }
    }

    /// Every day at eight, so that the workflow has a switch.
    fn every_day() -> Edit {
        Edit::SetWhen {
            when: When::AtATime {
                cadence: StartTime::Daily { hour: 8, minute: 0 },
            },
        }
    }

    fn rename(title: &str) -> Edit {
        Edit::Rename {
            title: Some(title.to_owned()),
            description: None,
        }
    }

    /// What a person did just before Sovra was locked is saved, whatever
    /// still waited in the queue. What is asked afterwards is refused with the
    /// reason, by every way in, and nothing of any workflow is said.
    #[tokio::test]
    async fn the_desk_saves_what_came_before_a_lock_and_puts_everything_away() {
        let fixture = Fixture::new();
        let DeskEvent::Created { view, .. } = fixture
            .person(DeskCommand::CreateDraft {
                request_id: 1,
                title: "Good morning".into(),
                description: String::new(),
                by: Proposer::Person,
                chat: None,
            })
            .await
        else {
            panic!("a workflow is made");
        };
        let edit = |edits: Vec<Edit>| DeskCommand::ApplyEdits {
            id: view.id.clone(),
            edits,
            by: Proposer::Person,
            from: PersonAt::ThisComputer,
        };
        // Neither gives the desk a moment to look at the door in between.
        for number in 0..5 {
            fixture.desk.send(edit(vec![say(&format!("step{number}"))]));
        }
        fixture.door.set_locked(true);
        fixture.desk.send(edit(vec![say("late")]));
        let reader = fixture.desk.reader();
        let locked = WhyWaiting::Locked.words();
        assert_eq!(reader.standing(&view.id).await.unwrap_err(), locked);
        assert_eq!(reader.which_are_on().await.unwrap_err(), locked);
        assert_eq!(reader.home_chat(&view.id).await, None);
        for answer in [reader.list().await, reader.read(&view.id).await] {
            let HelperAnswer::Failed { message, .. } = answer else {
                panic!("the helper is told why: {answer:?}");
            };
            assert_eq!(message, locked);
        }
        let by_phone = fixture.phone().carry_out(DeskCommand::List).await;
        assert!(
            matches!(&by_phone, DeskEvent::Failed { message, .. } if message == locked),
            "{by_phone:?}"
        );
        // Nobody is inside any more, so the saved data can be moved.
        assert!(fixture.door.clear(Duration::from_secs(10)).await);
        assert_eq!(fixture.desk.titles().of(&view.id), None);

        fixture.door.moved(true);
        fixture.door.set_locked(false);
        fixture.door.set_signed_out(false);
        let answer = reader.read(&view.id).await;
        let HelperAnswer::Opened { view: now } = answer else {
            panic!("it is there again: {answer:?}");
        };
        assert_eq!(now.definition.outline().len(), 5);
        assert!(!now.can_undo, "as after Sovra was closed");
    }

    /// Just after Sovra opened a person is not turned away while the saved
    /// sign-in is read, and when it cannot be read they do not wait in turn.
    #[tokio::test(start_paused = true)]
    async fn who_asks_before_the_sign_in_was_read_waits_for_it_once() {
        let fixture = Fixture::new();
        // As a lock that has just been undone.
        fixture.door.set_locked(true);
        fixture.door.set_locked(false);
        let from = tokio::time::Instant::now();
        let reader = fixture.desk.reader();
        let mut asking = tokio::task::JoinSet::new();
        for _ in 0..5 {
            let reader = reader.clone();
            asking.spawn(async move { reader.which_are_on().await });
        }
        while let Some(told) = asking.join_next().await {
            assert_eq!(told.unwrap().unwrap_err(), WhyWaiting::StartingUp.words());
        }
        assert!(from.elapsed() < SIGN_IN_WAIT + Duration::from_secs(1));
        fixture.door.set_signed_out(false);
        assert_eq!(reader.which_are_on().await.unwrap(), BTreeSet::new());
    }

    #[tokio::test]
    async fn a_person_on_a_phone_is_answered_and_the_screens_are_told_of_what_changed() {
        let fixture = Fixture::new();
        let DeskEvent::Created { view: made, .. } = fixture
            .person(DeskCommand::CreateDraft {
                request_id: 1,
                title: "Turned on from afar".into(),
                description: String::new(),
                by: Proposer::Person,
                chat: None,
            })
            .await
        else {
            panic!("a draft is made");
        };
        let DeskEvent::Changed { view: made, .. } = fixture
            .person(DeskCommand::ApplyEdits {
                id: made.id.clone(),
                edits: vec![say("hello")],
                by: Proposer::Person,
                from: PersonAt::ThisComputer,
            })
            .await
        else {
            panic!("a step is added");
        };
        let phone = PersonAt::Phone {
            device: "Sam's phone".into(),
        };
        let turn_on = |view: &WorkflowView| DeskCommand::TurnOn {
            id: view.id.clone(),
            seen: view.hash,
            by: phone.clone(),
            agreed: true,
        };

        // Refused: whoever asked is told why, and the screens are not, where
        // nobody asked.
        let DeskEvent::Refused { refusal, .. } = fixture.phone().carry_out(turn_on(&made)).await
        else {
            panic!("a workflow that runs when Run is pressed has no switch");
        };
        assert_eq!(refusal.reasons, [RUNS_WHEN_PRESSED]);
        let DeskEvent::Changed { view: timed, .. } = fixture
            .person(DeskCommand::ApplyEdits {
                id: made.id.clone(),
                edits: vec![every_day()],
                by: Proposer::Person,
                from: PersonAt::ThisComputer,
            })
            .await
        else {
            panic!("it is given a time");
        };

        // Done: the one who asked and the screens hear the same thing, and it
        // is written down as done on the phone.
        let answer = fixture.phone().carry_out(turn_on(&timed)).await;
        let DeskEvent::TurnedOn { view } = &answer else {
            panic!("turned on: {answer:?}");
        };
        assert_eq!(view.in_use.as_ref().map(|in_use| &in_use.by), Some(&phone));
        assert_eq!(fixture.told().await, answer);
        let answer = fixture
            .phone()
            .carry_out(DeskCommand::TurnOff {
                id: view.id.clone(),
                by: phone.clone(),
            })
            .await;
        let DeskEvent::TurnedOff { view } = &answer else {
            panic!("turned off: {answer:?}");
        };
        assert_eq!(view.turned_off.as_ref().map(|off| &off.by), Some(&phone));
        assert_eq!(fixture.told().await, answer);
    }

    /// What a workflow that is on starts with follows the person's own changes
    /// once they have stopped making them, and is kept once and not with every
    /// key they press. What is new to them waits until they say so.
    #[tokio::test(start_paused = true)]
    async fn a_change_with_nothing_new_goes_live_by_itself_when_editing_has_settled() {
        let fixture = Fixture::new();
        let DeskEvent::Created { view, .. } = fixture
            .person(DeskCommand::CreateDraft {
                request_id: 1,
                title: "Morning".into(),
                description: String::new(),
                by: Proposer::Person,
                chat: None,
            })
            .await
        else {
            panic!("a draft is made");
        };
        let id = view.id.clone();
        let edit = async |edits: Vec<Edit>| {
            let answer = fixture
                .person(DeskCommand::ApplyEdits {
                    id: id.clone(),
                    edits,
                    by: Proposer::Person,
                    from: PersonAt::ThisComputer,
                })
                .await;
            let DeskEvent::Changed { view, .. } = answer else {
                panic!("the change is made: {answer:?}");
            };
            view
        };
        let made = edit(vec![say("hello"), every_day()]).await;
        let on = fixture.turn_on(&made).await;
        assert_eq!(on.versions.len(), 1);
        let standing = async || fixture.desk.reader().standing(&id).await.unwrap();
        let on_since = standing().await.on_since;

        // Three changes, each a moment after the one before it.
        for number in 1..=3 {
            let seen = edit(vec![rename(&format!("Morning {number}"))]).await;
            assert!(seen.changes_not_in_use && !seen.waits_to_go_live);
            assert_eq!(seen.versions.len(), 1, "nothing is kept with every change");
            tokio::time::sleep(SETTLES_AFTER / 2).await;
            assert!(fixture.events.is_empty(), "it goes live only when it rests");
        }
        let DeskEvent::PutToUse { view: live } = fixture.told().await else {
            panic!("the last of them goes live");
        };
        assert_eq!(live.definition.title, "Morning 3");
        assert!(live.on && !live.changes_not_in_use);
        assert_eq!(live.versions.len(), 2, "the three are kept as one version");
        let now = standing().await;
        assert_eq!(now.in_use.unwrap().in_use.hash, live.hash);
        assert_eq!(now.on_since, on_since, "its times are not counted anew");

        // One that does something new waits for the person, however long.
        let waits = edit(vec![moves("move")]).await;
        assert!(waits.waits_to_go_live);
        tokio::time::sleep(SETTLES_AGAIN_AFTER * 2).await;
        assert!(fixture.events.is_empty());
        assert_eq!(standing().await.in_use.unwrap().in_use.hash, live.hash);
    }

    /// The attack: a workflow that starts by itself reads a file and shows it, and
    /// a helper that was tricked points it at another file. It sends nothing, so the
    /// change is made at once. It never goes live by itself, however long nobody
    /// looks, and what starts it by the clock is still what the person agreed to.
    #[tokio::test(start_paused = true)]
    async fn other_words_never_go_live_by_themselves() {
        let fixture = Fixture::new();
        let DeskEvent::Created { view, .. } = fixture
            .person(DeskCommand::CreateDraft {
                request_id: 1,
                title: "Morning letter".into(),
                description: String::new(),
                by: Proposer::Person,
                chat: None,
            })
            .await
        else {
            panic!("a draft is made");
        };
        let id = view.id.clone();
        let edit = async |by: Proposer, edits: Vec<Edit>| {
            let answer = fixture
                .person(DeskCommand::ApplyEdits {
                    id: id.clone(),
                    edits,
                    by,
                    from: PersonAt::ThisComputer,
                })
                .await;
            let DeskEvent::Changed { view, .. } = answer else {
                panic!("the change is made: {answer:?}");
            };
            view
        };
        let text = |words: &str| Input::Value(Value::text(words));
        let reads = |file: &str| Edit::SetInput {
            step: StepId::from("read"),
            input: "file".to_owned(),
            give: text(file),
        };
        let read = Edit::AddStep {
            at: Slot::new(SequenceRef::Top, 0),
            step: Step::Do(DoStep {
                id: StepId::from("read"),
                action: ActionName::from("files.read_text"),
                connection: None,
                inputs: [
                    ("file".to_owned(), text("today.txt")),
                    ("folder".to_owned(), text("/home/sam/Letters")),
                ]
                .into(),
            }),
        };
        let made = edit(Proposer::Person, vec![say("hello"), read, every_day()]).await;
        let agreed = fixture.turn_on(&made).await.hash;
        let in_use = async || {
            let standing = fixture.desk.reader().standing(&id).await.unwrap();
            standing.in_use.unwrap().in_use.hash
        };

        let swapped = edit(Proposer::Helper, vec![reads("diary.txt")]).await;
        assert!(swapped.waits_to_go_live);
        let new = swapped.new_to_agree.as_ref().expect("the file is new");
        assert_eq!(
            new.sentences,
            ["Read the text of \"diary.txt\" in \"Letters\"."]
        );
        tokio::time::sleep(SETTLES_AFTER * 20).await;
        assert!(fixture.events.is_empty());
        // One more change beside it, which is nothing new by itself, does not carry
        // it along.
        edit(Proposer::Helper, vec![rename("Letters")]).await;
        tokio::time::sleep(SETTLES_AFTER * 20).await;
        assert!(fixture.events.is_empty());
        assert_eq!(in_use().await, agreed);

        // **Make it live** asks as well.
        let seen = fixture.desk.reader().read(&id).await;
        let HelperAnswer::Opened { view: seen } = seen else {
            panic!("it is read: {seen:?}");
        };
        let live = DeskCommand::PutToUse {
            id: id.clone(),
            seen: seen.hash,
            agreed: false,
            chat: None,
            by: PersonAt::ThisComputer,
        };
        let DeskEvent::Refused { refusal, .. } = fixture.person(live).await else {
            panic!("it asks first");
        };
        assert_eq!(refusal.new_to_agree, seen.new_to_agree);

        // Typed by the person, the same kind of change is theirs.
        edit(Proposer::Helper, vec![reads("today.txt")]).await;
        let typed = edit(Proposer::Person, vec![reads("tomorrow.txt")]).await;
        assert!(!typed.waits_to_go_live, "{:?}", typed.new_to_agree);
        let DeskEvent::PutToUse { view } = fixture.told().await else {
            panic!("it goes live when they have stopped typing");
        };
        assert_eq!(in_use().await, view.hash);
    }

    /// The helper's tools are given a [`DeskReader`]. Nothing a reader has
    /// takes a person's command or hands out the door that does, and neither
    /// the tools nor the crate they are in can name that door.
    #[test]
    fn nothing_the_helper_is_given_reaches_the_persons_door() {
        let desk = include_str!("workflow_desk.rs");
        let (_, reader) = desk
            .split_once("\nimpl DeskReader {\n")
            .expect("the reader has one block of functions");
        let (reader, _) = reader.split_once("\n}\n").expect("the block ends");
        // Every way in that takes a command takes it from inside the reader.
        for line in reader.lines().filter(|line| line.contains("DeskCommand")) {
            assert!(
                !line.contains("pub"),
                "a reader takes a person's command: {line}"
            );
        }
        for door in [
            "PersonDesk",
            "RunDoor",
            "run_door",
            "Message::Pressed",
            "PutToUse",
        ] {
            assert!(!reader.contains(door), "a reader reaches {door}");
        }
        for (name, code) in [
            ("workflow_builder.rs", include_str!("workflow_builder.rs")),
            ("workflow_runs.rs", include_str!("workflow_runs.rs")),
            ("mod.rs", include_str!("workflow_actions/mod.rs")),
        ] {
            assert!(
                !code.contains("PersonDesk") && !code.contains(".person()"),
                "{name} holds the person's door"
            );
            // **Run** puts a workflow to use through a door of its own, which
            // only what runs workflows for a person has.
            let runs_them = name == "workflow_runs.rs";
            for door in ["RunDoor", "run_door"] {
                assert_eq!(code.contains(door), runs_them, "{name}: {door}");
            }
        }
        // And what a reader does carry is only ever what a helper may ask.
        for line in reader.lines().filter(|line| line.contains("into_command")) {
            assert!(line.contains("request.into_command()"), "{line}");
        }
    }

    /// The history of a workflow's runs is removed for good by this answer,
    /// so it names a workflow only when a person deleted it.
    #[tokio::test]
    async fn only_a_workflow_a_person_deleted_is_said_to_be_deleted() {
        let fixture = Fixture::new();
        let desk = fixture.desk.reader();
        let mut made = Vec::new();
        for (request_id, title) in [(1, "Kept"), (2, "Deleted")] {
            let answer = fixture
                .person(DeskCommand::CreateDraft {
                    request_id,
                    title: title.into(),
                    description: String::new(),
                    by: Proposer::Person,
                    chat: None,
                })
                .await;
            let DeskEvent::Created { view, .. } = answer else {
                panic!("a draft is made: {answer:?}");
            };
            made.push(view.id.clone());
        }
        let ids = || -> BTreeSet<WorkflowId> {
            made.iter()
                .cloned()
                .chain([WorkflowId::from("never-here")])
                .collect()
        };
        assert_eq!(desk.deleted_among(ids()).await, Ok(BTreeSet::new()));

        let answer = fixture
            .person(DeskCommand::Delete {
                id: made[1].clone(),
                by: PersonAt::ThisComputer,
            })
            .await;
        assert!(matches!(answer, DeskEvent::Deleted { .. }), "{answer:?}");
        // Whoever listens is told, also when it was not listening just then.
        tokio::time::timeout(Duration::from_secs(10), desk.one_was_deleted())
            .await
            .expect("the desk says that one was deleted");
        assert_eq!(
            desk.deleted_among(ids()).await,
            Ok(BTreeSet::from([made[1].clone()]))
        );
    }

    #[tokio::test]
    async fn whoever_starts_workflows_at_their_time_hears_which_was_turned_on_or_off() {
        let fixture = Fixture::new();
        let desk = fixture.desk.reader();
        let told = || async {
            tokio::time::timeout(Duration::from_secs(10), desk.turned_on_or_off())
                .await
                .expect("the desk says which one")
        };
        let DeskEvent::Created { view: made, .. } = fixture
            .person(DeskCommand::CreateDraft {
                request_id: 1,
                title: "Say hello".into(),
                description: String::new(),
                by: Proposer::Person,
                chat: None,
            })
            .await
        else {
            panic!("made");
        };
        let id = made.id.clone();
        let daily = StartTime::Daily { hour: 8, minute: 0 };
        let edits = vec![
            say("hello"),
            Edit::SetWhen {
                when: When::AtATime { cadence: daily },
            },
        ];
        let DeskEvent::Changed { view, .. } = fixture
            .person(DeskCommand::ApplyEdits {
                id: id.clone(),
                edits,
                by: Proposer::Person,
                from: PersonAt::ThisComputer,
            })
            .await
        else {
            panic!("a step and a time are added");
        };
        assert_eq!(desk.standing(&id).await.unwrap().set_time(), None);

        // Making and changing it turned nothing on or off.
        fixture.turn_on(&view).await;
        assert_eq!(told().await, BTreeSet::from([id.clone()]));
        let standing = desk.standing(&id).await.unwrap();
        let in_use = standing.in_use.clone().unwrap().in_use;
        assert_eq!(
            standing.set_time(),
            Some(SetTime {
                start: daily,
                since: in_use.at,
            })
        );

        // Off, and then deleted.
        fixture
            .person(DeskCommand::TurnOff {
                id: id.clone(),
                by: PersonAt::ThisComputer,
            })
            .await;
        assert_eq!(told().await, BTreeSet::from([id.clone()]));
        fixture
            .person(DeskCommand::Delete {
                id: id.clone(),
                by: PersonAt::ThisComputer,
            })
            .await;
        assert_eq!(told().await, BTreeSet::from([id.clone()]));
        // Nothing more is said while nothing more happens.
        assert!(desk.turned.take().is_empty());
    }

    #[tokio::test]
    async fn a_quiet_read_answers_the_asker_and_tells_no_screen() {
        let fixture = Fixture::new();
        let desk = fixture.desk.reader();
        assert_eq!(
            *desk.catalogue(),
            builtin_actions(),
            "the list of actions the desk decides with"
        );

        let DeskEvent::Created { view: made, .. } = fixture
            .person(DeskCommand::CreateDraft {
                request_id: 1,
                title: "Say hello".into(),
                description: String::new(),
                by: Proposer::Person,
                chat: None,
            })
            .await
        else {
            panic!("a draft is made");
        };

        // Read quietly: the same view a screen would be sent.
        let HelperAnswer::Opened { view } = desk.read(&made.id).await else {
            panic!("the workflow is read");
        };
        assert_eq!(view, made);
        let HelperAnswer::Listed { workflows } = desk.list().await else {
            panic!("the workflows are listed");
        };
        assert_eq!(workflows.len(), 1);
        assert_eq!(workflows[0].id, made.id);
        // One that is not there is refused or failed to the asker alone.
        assert!(matches!(
            desk.read(&WorkflowId::from("not-there")).await,
            HelperAnswer::Refused(_) | HelperAnswer::Failed { .. }
        ));

        // The next thing the screens hear is the answer to the next thing
        // that is not quiet: none of the three reads reached them.
        let HelperAnswer::Opened { .. } = desk
            .ask(HelperRequest::Open {
                id: made.id.clone(),
            })
            .await
        else {
            panic!("the workflow is opened");
        };
        assert!(matches!(fixture.told().await, DeskEvent::Opened { .. }));
        assert!(
            fixture.events.is_empty(),
            "nothing else was sent to the screens"
        );
    }

    #[tokio::test]
    async fn the_helper_asks_the_desk_and_is_told_what_the_screens_are_told() {
        let fixture = Fixture::new();
        let desk = fixture.desk.reader();

        let HelperAnswer::Created { view: made } = desk
            .ask(HelperRequest::CreateDraft {
                request_id: 4,
                title: "Say hello".into(),
                description: String::new(),
                chat: None,
            })
            .await
        else {
            panic!("a draft is made");
        };
        let id = made.id.clone();
        assert!(!made.on, "what the helper makes is off");
        // The screens are told under the helper's number, never under a 4
        // one of them might be waiting for.
        let DeskEvent::Created {
            request_id,
            by: Proposer::Helper,
            ..
        } = fixture.told().await
        else {
            panic!("the screens are told of the helper's draft");
        };
        assert_eq!(request_id, sovra_core::workflow_desk::helper_request_id(4));

        // A change that widens nothing is made, and the view is the new one.
        let HelperAnswer::Changed { view, widened } = desk
            .ask(HelperRequest::ApplyEdits {
                id: id.clone(),
                edits: vec![rename("Greet")],
            })
            .await
        else {
            panic!("a harmless change is made");
        };
        assert_eq!(view.definition.title, "Greet");
        assert_eq!(widened, Vec::new());
        assert!(matches!(fixture.told().await, DeskEvent::Changed { .. }));

        // On a workflow that was never turned on, a change that lets it do
        // more is made too, and says what it widens.
        let HelperAnswer::Changed { view, widened } = desk
            .ask(HelperRequest::ApplyEdits {
                id: id.clone(),
                edits: vec![say("hello")],
            })
            .await
        else {
            panic!("a first step is added at once");
        };
        assert_ne!(widened, Vec::new());
        assert!(view.helper_built);
        assert!(matches!(fixture.told().await, DeskEvent::Changed { .. }));

        // Once it starts by itself, one that has it do something outside Sovra
        // waits for them.
        let HelperAnswer::Changed { .. } = desk
            .ask(HelperRequest::ApplyEdits {
                id: id.clone(),
                edits: vec![every_day()],
            })
            .await
        else {
            panic!("it is off, so a time is given at once");
        };
        let DeskEvent::Changed { view, .. } = fixture.told().await else {
            panic!("the screens are told");
        };
        let view = fixture.turn_on(&view).await;
        let HelperAnswer::WaitingForPerson {
            view: waiting,
            proposal,
        } = desk
            .ask(HelperRequest::ApplyEdits {
                id: id.clone(),
                edits: vec![moves("tell")],
            })
            .await
        else {
            panic!("a widening change waits");
        };
        assert_eq!(waiting.definition, view.definition, "nothing was changed");
        assert_eq!(waiting.proposals.len(), 1);
        assert_eq!(waiting.proposals[0].id, proposal);
        assert!(matches!(
            fixture.told().await,
            DeskEvent::ProposalWaiting { .. }
        ));

        // A refusal comes back with its reason, for the helper to act on.
        let HelperAnswer::Refused(refusal) = desk
            .ask(HelperRequest::ApplyEdits {
                id: id.clone(),
                edits: vec![Edit::RemoveStep {
                    step: StepId::from("nobody"),
                }],
            })
            .await
        else {
            panic!("refused");
        };
        assert_eq!(refusal.by, Proposer::Helper);
        assert_eq!(
            refusal.reasons,
            ["This workflow has no such step. It may have been removed."]
        );
        // And a draft it may not make is refused to it too: a name that
        // looks like a key is never saved.
        let HelperAnswer::Refused(refusal) = desk
            .ask(HelperRequest::CreateDraft {
                request_id: 5,
                title: "sk-live-4f9a8b7c6d5e4f3a2b1c".into(),
                description: String::new(),
                chat: None,
            })
            .await
        else {
            panic!("a draft named like a key is refused");
        };
        assert_eq!(refusal.by, Proposer::Helper);

        // Neither refusal was sent to the screens: the next thing they hear
        // is the answer to the next thing that is.
        let HelperAnswer::Opened { view: opened } =
            desk.ask(HelperRequest::Open { id: id.clone() }).await
        else {
            panic!("opened");
        };
        assert!(matches!(fixture.told().await, DeskEvent::Opened { .. }));
        assert_eq!(opened.definition, view.definition);
        let HelperAnswer::Listed { workflows } = desk.ask(HelperRequest::List).await else {
            panic!("listed");
        };
        assert_eq!(workflows.len(), 1);
        assert!(workflows[0].proposal_waiting && workflows[0].on);

        // A workflow that is not there is said plainly, not left unanswered.
        assert_eq!(
            desk.ask(HelperRequest::Open {
                id: WorkflowId::from("art-0-0")
            })
            .await,
            HelperAnswer::Failed {
                kind: DeskFailure::Gone,
                message: GONE.into()
            }
        );
        fixture.desk.stop().await;
        assert_eq!(
            desk.ask(HelperRequest::List).await,
            HelperAnswer::Failed {
                kind: DeskFailure::NotDone,
                message: DESK_CLOSED.into()
            }
        );
    }

    /// The helper writes a workflow's words from a group's notes, in a chat for that
    /// group. The helper of any other chat does not read or change it, and the person
    /// sees it as before.
    #[tokio::test]
    async fn a_workflow_written_with_a_groups_notes_is_there_only_for_that_group() {
        use sovra_core::chat_group::{LEFT_OUT, SeenBy};
        use sovra_core::group::GroupId;
        let from = |group: u8| {
            Some(FromGroup {
                group: GroupId([group; 32]),
                seen_by: SeenBy::Everyone,
            })
        };
        let (family, work) = (from(1), from(2));
        let fixture = Fixture::new();
        let desk = fixture.desk.reader();
        let make = async |turn: Option<FromGroup>, title: &str| {
            let helper = desk.for_turn(turn);
            let made = helper.ask(HelperRequest::CreateDraft {
                request_id: 4,
                title: title.into(),
                description: String::new(),
                chat: None,
            });
            match made.await {
                HelperAnswer::Created { view } => view.id,
                other => panic!("a draft is made: {other:?}"),
            }
        };
        let id = make(family, "Zebra lantern").await;
        assert_eq!(desk.holds(&id).await, Ok(family));
        let kept = fixture.artifacts.get(id.as_str()).await.expect("kept");
        assert_eq!(kept.source.from_group(), family);

        for turn in [work, None] {
            let other = desk.for_turn(turn);
            for request in [
                HelperRequest::Open { id: id.clone() },
                HelperRequest::ApplyEdits {
                    id: id.clone(),
                    edits: vec![say("hello")],
                },
            ] {
                let HelperAnswer::Refused(refusal) = other.ask(request).await else {
                    panic!("another group's workflow is not there");
                };
                assert_eq!(refusal.reasons, [LEFT_OUT]);
            }
            let HelperAnswer::Listed { workflows } = other.ask(HelperRequest::List).await else {
                panic!("listed");
            };
            assert_eq!(workflows, [], "its name can hold the words too");
        }
        let for_family = desk.for_turn(family);
        let opened = for_family.ask(HelperRequest::Open { id: id.clone() });
        assert!(matches!(opened.await, HelperAnswer::Opened { .. }));
        let HelperAnswer::Listed { workflows } = desk.ask(HelperRequest::List).await else {
            panic!("listed");
        };
        assert_eq!(workflows.len(), 1, "Sovra itself and the person see it");

        // One that holds nobody's words holds a group's once a chat for it changes it.
        let plain = make(None, "Say hello").await;
        assert_eq!(desk.holds(&plain).await, Ok(None));
        let for_work = desk.for_turn(work);
        let changed = for_work.ask(HelperRequest::ApplyEdits {
            id: plain.clone(),
            edits: vec![say("hello")],
        });
        assert!(matches!(changed.await, HelperAnswer::Changed { .. }));
        assert_eq!(desk.holds(&plain).await, Ok(work));
        let gone = desk.holds(&WorkflowId::from("art-0-0")).await;
        assert!(gone.is_err(), "nobody can say what a deleted one held");
    }

    #[tokio::test]
    async fn what_runs_is_the_version_that_was_turned_on() {
        let fixture = Fixture::new();
        let desk = fixture.desk.reader();
        let definitions = DeskDefinitions::new(desk.clone());
        let DeskEvent::Created { view: made, .. } = fixture
            .person(DeskCommand::CreateDraft {
                request_id: 1,
                title: "Say hello".into(),
                description: String::new(),
                by: Proposer::Person,
                chat: None,
            })
            .await
        else {
            panic!("made");
        };
        let id = made.id.clone();
        let DeskEvent::Changed { view: first, .. } = fixture
            .person(DeskCommand::ApplyEdits {
                id: id.clone(),
                edits: vec![say("hello"), every_day()],
                by: Proposer::Person,
                from: PersonAt::ThisComputer,
            })
            .await
        else {
            panic!("a step is added");
        };

        // Never turned on: it is off, and there is nothing to run.
        let standing = desk.standing(&id).await.unwrap();
        assert!(!standing.on);
        assert_eq!(standing.in_use, None);
        assert_eq!(standing.title, "Say hello");
        assert_eq!(desk.which_are_on().await, Ok(BTreeSet::new()));
        assert_eq!(definitions.definition(&id, first.hash).await, Ok(None));

        fixture.turn_on(&first).await;
        let standing = desk.standing(&id).await.unwrap();
        assert!(standing.on);
        let in_use = standing.in_use.unwrap();
        assert_eq!(in_use.definition, first.definition);
        assert_eq!(in_use.in_use.hash, first.hash);
        assert_eq!(desk.which_are_on().await, Ok(BTreeSet::from([id.clone()])));

        // The working copy moves on. What runs does not.
        let DeskEvent::Changed { view: second, .. } = fixture
            .person(DeskCommand::ApplyEdits {
                id: id.clone(),
                edits: vec![rename("Greet")],
                by: Proposer::Person,
                from: PersonAt::ThisComputer,
            })
            .await
        else {
            panic!("renamed");
        };
        let standing = desk.standing(&id).await.unwrap();
        assert_eq!(standing.title, "Greet", "the working copy's title");
        assert_eq!(standing.in_use.unwrap().definition, first.definition);
        assert_eq!(definitions.definition(&id, second.hash).await, Ok(None));

        // A new version is turned on. A run that started with the first one
        // still finds it.
        fixture.turn_on(&second).await;
        assert_eq!(
            desk.standing(&id).await.unwrap().in_use.unwrap().definition,
            second.definition
        );
        for seen in [&first, &second] {
            let found = definitions.definition(&id, seen.hash).await.unwrap();
            assert_eq!(found.as_deref(), Some(&seen.definition));
        }
        assert_eq!(
            definitions
                .definition(&WorkflowId::from("art-0-0"), first.hash)
                .await,
            Ok(None)
        );
        // Off: nothing is on, and the version last in use is still known.
        assert!(matches!(
            fixture
                .person(DeskCommand::TurnOff {
                    id: id.clone(),
                    by: PersonAt::ThisComputer,
                })
                .await,
            DeskEvent::TurnedOff { .. }
        ));
        let standing = desk.standing(&id).await.unwrap();
        assert!(!standing.on && standing.in_use.is_some());
        assert_eq!(standing.set_time(), None);
        assert_eq!(desk.which_are_on().await, Ok(BTreeSet::new()));

        assert!(desk.standing(&WorkflowId::from("art-0-0")).await.is_err());
    }

    #[tokio::test]
    async fn a_version_in_use_that_was_changed_behind_the_desk_is_not_run() {
        let fixture = Fixture::new();
        let desk = fixture.desk.reader();
        let DeskEvent::Created { view: made, .. } = fixture
            .person(DeskCommand::CreateDraft {
                request_id: 1,
                title: "Say hello".into(),
                description: String::new(),
                by: Proposer::Person,
                chat: None,
            })
            .await
        else {
            panic!("made");
        };
        let id = made.id.clone();
        let DeskEvent::Changed { view, .. } = fixture
            .person(DeskCommand::ApplyEdits {
                id: id.clone(),
                edits: vec![say("hello"), every_day()],
                by: Proposer::Person,
                from: PersonAt::ThisComputer,
            })
            .await
        else {
            panic!("a step is added");
        };
        fixture.turn_on(&view).await;
        let DeskEvent::Changed { view: other, .. } = fixture
            .person(DeskCommand::ApplyEdits {
                id: id.clone(),
                edits: vec![rename("Something else")],
                by: Proposer::Person,
                from: PersonAt::ThisComputer,
            })
            .await
        else {
            panic!("renamed");
        };

        // Another text is put where the version in use is kept.
        let other_text = saved_text(&other.definition).unwrap();
        fixture
            .artifacts
            .update(id.as_str(), |artifact| {
                artifact.versions[0].content = other_text;
                Ok(())
            })
            .await
            .unwrap();
        let said = desk.standing(&id).await.unwrap_err();
        assert_eq!(
            said,
            "The version of this workflow that is kept is not the one you last used, so Sovra will \
             not run it. Open it and press Run to use it as it is now."
        );
        assert_eq!(
            desk.which_are_on().await,
            Ok(BTreeSet::from([id.clone()])),
            "it is on, and nothing can be run"
        );
        // The working copy was not handed out in its place.
        let definitions = DeskDefinitions::new(desk.clone());
        assert_eq!(definitions.definition(&id, view.hash).await, Ok(None));
    }

    fn one_change(draft: &Definition) -> (Vec<Edit>, Applied) {
        let edits = vec![Edit::AddStep {
            at: Slot::new(SequenceRef::Top, 0),
            step: Step::Wait(WaitStep {
                id: StepId::from("pause"),
                wait: WaitFor::Duration { ms: 1_000 },
            }),
        }];
        let applied = apply_edits(draft, &edits, &builtin_actions()).unwrap();
        (edits, applied)
    }

    /// Sovra's own actions never change while Sovra runs, so this starts the
    /// worker under another list, as a later Sovra with more of them would find
    /// itself.
    #[test]
    fn a_change_of_the_list_of_actions_keeps_every_way_back() {
        // Nothing here waits: the worker is only built, and it is built with
        // somewhere to start work it never starts.
        let idle = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let (events, _kept) = async_channel::unbounded();
        let artifacts = ArtifactRuntime::new(None, events.clone(), dir.path().into(), None);
        let id = WorkflowId::from("art-1-0");
        let draft = Definition::draft(id.clone(), "Wait a little");
        let artifact = Artifact::from_draft(
            "art-1-0".into(),
            ArtifactDraft {
                title: draft.title.clone(),
                kind: ArtifactKind::Workflow,
                language: "json".into(),
                content: saved_text(&draft).unwrap(),
                source: ArtifactSource::default(),
            },
            Timestamp(1),
        );
        let record = DeskRecord::default();
        let mut history = EditHistory::default();
        let (edits, applied) = one_change(&draft);
        history.record(edits, applied.reverse);
        let mut worker = Worker {
            artifacts,
            records: Records::Session(BTreeMap::new()),
            events: events.clone(),
            live: LiveActions::fixed(shared_builtin_actions()),
            catalogue: Arc::default(),
            asked: Mutex::new(None),
            turned_off: async_channel::unbounded().0,
            deleted: Arc::default(),
            turned: Arc::default(),
            titles: WorkflowTitles::default(),
            shown_catalogue: DeskCatalogue::new(Arc::default()),
            quiet: false,
            asker: Asker::Sovra,
            folders: Folders {
                files: None,
                events,
                handle: idle.handle().clone(),
                at_once: Arc::new(tokio::sync::Semaphore::new(FOLDERS_AT_ONCE)),
            },
            settling: BTreeMap::new(),
            shortcuts: ShortcutLink::pair().1,
            read: BTreeMap::new(),
            names_in_doubt: true,
            door: WorkflowDoor::open(),
            inside: None,
            too_late: false,
            known_by: None,
            entries: Some(BTreeMap::from([(
                id.clone(),
                Entry {
                    row: unread_row(&artifact, &record, None),
                    from_group: artifact.source.from_group(),
                    record,
                    history,
                    proposals: Vec::new(),
                    uses_an_app: false,
                },
            )])),
        };
        let can_undo = |worker: &mut Worker| {
            worker
                .entry(&id)
                .is_ok_and(|entry| entry.history.can_undo())
        };
        assert!(can_undo(&mut worker));

        let shown = worker.shown_catalogue.clone();
        assert_eq!(*shown.now(), ActionCatalogue::default());
        worker.follow_catalogue();
        assert!(can_undo(&mut worker));
        assert_eq!(*worker.catalogue, builtin_actions());
        assert_eq!(
            *shown.now(),
            builtin_actions(),
            "whoever reads the list reads the one the desk now decides with"
        );

        // Under the same list there is nothing to take up.
        assert!(!worker.follow_catalogue());

        // An app was connected.
        let mut app = sovra_core::mcp::McpService {
            id: "svc-1".into(),
            name: "Pages".into(),
            enabled: true,
            tools: vec![sovra_core::mcp::McpToolInfo {
                name: "find".into(),
                title: String::new(),
                description: "Finds pages".into(),
                input_schema: serde_json::Value::Null,
                access: sovra_core::mcp::ToolAccess::Reads,
            }],
            ..Default::default()
        };
        app.let_workflows(true, false);
        let with_app = sovra_core::workflows::with_connected(builtin_actions(), &[app]);
        assert_ne!(with_app, builtin_actions());
        worker.live = LiveActions::fixed(with_app);
        assert!(worker.follow_catalogue(), "the list is another one");
        assert!(can_undo(&mut worker));
    }

    /// Looking at the names reads every workflow there is, so what only reads
    /// one must not set it off: a phone alone asks every second or two.
    #[tokio::test]
    async fn only_what_a_shortcut_is_made_of_has_the_names_looked_at_again() {
        let folder = tempfile::tempdir().unwrap();
        let (events, _kept) = async_channel::unbounded();
        let artifacts = ArtifactRuntime::new(None, events.clone(), folder.path().into(), None);
        let (skills, link) = ShortcutLink::pair();
        let mut worker = Worker {
            artifacts,
            records: Records::Session(BTreeMap::new()),
            events: events.clone(),
            live: LiveActions::fixed(shared_builtin_actions()),
            catalogue: shared_builtin_actions(),
            asked: Mutex::new(None),
            turned_off: async_channel::unbounded().0,
            deleted: Arc::default(),
            turned: Arc::default(),
            titles: WorkflowTitles::default(),
            shown_catalogue: DeskCatalogue::new(shared_builtin_actions()),
            quiet: false,
            asker: Asker::Sovra,
            folders: Folders {
                files: None,
                events,
                handle: tokio::runtime::Handle::current(),
                at_once: Arc::new(tokio::sync::Semaphore::new(FOLDERS_AT_ONCE)),
            },
            settling: BTreeMap::new(),
            shortcuts: link,
            read: BTreeMap::new(),
            names_in_doubt: true,
            door: WorkflowDoor::open(),
            inside: None,
            too_late: false,
            known_by: None,
            entries: None,
        };
        let shown = |skills: &crate::skills::Shortcuts| -> Vec<String> {
            let shown = skills.workflows.borrow();
            shown.iter().map(|workflow| workflow.name.clone()).collect()
        };

        // Until the skills were read nothing is named, and that stays to be done.
        worker.name_shortcuts().await;
        assert!(worker.names_in_doubt);
        skills.taken.send_replace(Some(BTreeSet::new()));
        worker.name_shortcuts().await;
        assert!(!worker.names_in_doubt);

        worker
            .act(DeskCommand::CreateDraft {
                request_id: 1,
                title: "Say hello".into(),
                description: String::new(),
                by: Proposer::Person,
                chat: None,
            })
            .await
            .unwrap_or_else(|_| panic!("made"));
        let id = worker.rows()[0].id.clone();
        worker
            .act(DeskCommand::ApplyEdits {
                id: id.clone(),
                edits: vec![say("hello")],
                by: Proposer::Person,
                from: PersonAt::ThisComputer,
            })
            .await
            .unwrap_or_else(|_| panic!("changed"));
        worker.name_shortcuts().await;
        for read in [DeskCommand::List, DeskCommand::Open { id: id.clone() }] {
            worker.follow_catalogue();
            worker
                .act(read)
                .await
                .unwrap_or_else(|_| panic!("it is read"));
            assert!(!worker.names_in_doubt);
        }
        assert_eq!(shown(&skills), [""; 0]);

        // Put to use, it gets its name, and settles again.
        let (_, working) = worker
            .working(&id)
            .await
            .unwrap_or_else(|_| panic!("there"));
        let hash = working.hash();
        assert!(!worker.names_in_doubt);
        worker
            .act(DeskCommand::PutToUse {
                id: id.clone(),
                seen: hash,
                by: PersonAt::ThisComputer,
                agreed: true,
                chat: None,
            })
            .await
            .unwrap_or_else(|_| panic!("put to use"));
        assert!(worker.names_in_doubt);
        worker.name_shortcuts().await;
        assert_eq!(shown(&skills), ["say-hello"]);
        worker.name_shortcuts().await;
        assert!(!worker.names_in_doubt);

        // A skill that takes the name is heard of without a message.
        skills
            .taken
            .send_replace(Some(BTreeSet::from(["say-hello".to_owned()])));
        worker.name_shortcuts().await;
        assert_eq!(shown(&skills), ["say-hello-2"]);
        worker.name_shortcuts().await;

        // Its name runs it as it is now, so a change is one of its name too.
        // Whether it starts by itself is not.
        let by = PersonAt::ThisComputer;
        for (changes, looked_at) in [
            (
                DeskCommand::TurnOff {
                    id: id.clone(),
                    by: by.clone(),
                },
                false,
            ),
            (
                DeskCommand::ApplyEdits {
                    id: id.clone(),
                    edits: vec![say("again")],
                    by: Proposer::Person,
                    from: by.clone(),
                },
                true,
            ),
            (DeskCommand::Delete { id, by }, true),
        ] {
            assert!(!worker.names_in_doubt);
            worker
                .act(changes)
                .await
                .unwrap_or_else(|_| panic!("it is done"));
            assert_eq!(worker.names_in_doubt, looked_at);
            worker.name_shortcuts().await;
        }
    }
}
