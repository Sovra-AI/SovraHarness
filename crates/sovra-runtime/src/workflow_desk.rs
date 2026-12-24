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

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use sovra_core::artifacts::{
    Artifact, ArtifactDraft, ArtifactEvent, ArtifactKind, ArtifactSource, ArtifactVersion,
    clean_title,
};
use sovra_core::workflow_desk::{
    Asked, ChangeKind, DESK_RECORD, Decision, DeskCommand, DeskEvent, DeskRecord, DeskRefusal,
    KeptWhy, MAX_WORKFLOWS, PersonAt, Proposal, ProposalId, Proposer, Settled, TurnOnFacts,
    UNTITLED, ViewParts, WorkflowRow, WorkflowView, decide, evaluate_proposal, order_rows,
    saved_text, turn_on_blockers, view, widened_words,
};
use sovra_core::workflows::{
    ActionCatalogue, Applied, Definition, DefinitionHash, Edit, EditHistory, StepId, Widening,
    WorkflowId, apply_edits, apply_reverse, builtin_actions, check, widenings,
};
use sovra_core::{Event, MemoryStore, Timestamp};

use crate::artifacts::ArtifactRuntime;

/// Changes that may wait their turn. A drag sends many small ones.
const QUEUE: usize = 256;
/// How long stopping waits for a change that is being saved.
const STOP_WAIT: Duration = Duration::from_secs(10);

const NOT_SAVED: &str = "Sovra could not save this change, so it was not made. Try again.";
const COULD_NOT_OPEN: &str = "Your workflows could not be opened. Try again.";
const GONE: &str = "That workflow is no longer here.";
const BUSY: &str = "Too many changes are waiting. Wait a moment and try again.";
const NOT_DELETED: &str = "Sovra could not delete this workflow. It is still saved.";

enum Message {
    Command(DeskCommand),
    /// **Delete** was pressed on the Artifacts page. A workflow is deleted by
    /// the desk's rules wherever the request comes from.
    DeleteArtifact {
        id: String,
    },
}

pub(crate) struct WorkflowDesk {
    messages: Sender<Message>,
    events: Sender<Event>,
    task: tokio::task::JoinHandle<()>,
}

impl WorkflowDesk {
    pub(crate) fn start(
        store: Option<Arc<dyn MemoryStore>>,
        artifacts: ArtifactRuntime,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (messages, inbox) = async_channel::bounded(QUEUE);
        let worker = Worker {
            artifacts,
            records: store.map_or_else(|| Records::Session(BTreeMap::new()), Records::Store),
            events: events.clone(),
            catalogue: builtin_actions(),
            entries: None,
        };
        let task = handle.spawn(worker.run(inbox));
        Self {
            messages,
            events,
            task,
        }
    }

    pub(crate) fn send(&self, command: DeskCommand) {
        let (id, request_id) = named_in(&command);
        if self.messages.try_send(Message::Command(command)).is_err() {
            let _ = self.events.try_send(Event::WorkflowDesk(DeskEvent::Failed {
                id,
                request_id,
                message: BUSY.into(),
            }));
        }
    }

    /// Deletes a saved item for the Artifacts page: by the desk's rules when
    /// it is a workflow, and as the library always has when it is not.
    pub(crate) fn delete_artifact(&self, id: String) {
        if self
            .messages
            .try_send(Message::DeleteArtifact { id })
            .is_err()
        {
            let _ = self
                .events
                .try_send(Event::Artifacts(ArtifactEvent::Error(BUSY.into())));
        }
    }

    /// Lets the change that is being saved finish, and what is queued behind
    /// it, then ends the worker.
    pub(crate) async fn stop(self) {
        self.messages.close();
        let mut task = self.task;
        if tokio::time::timeout(STOP_WAIT, &mut task).await.is_err() {
            tracing::warn!("workflow changes were still being saved when Sovra stopped");
            task.abort();
        }
    }
}

/// The workflow and the request a command names, for an answer that has
/// nothing else to say which command it is about.
fn named_in(command: &DeskCommand) -> (Option<WorkflowId>, Option<u64>) {
    match command {
        DeskCommand::List => (None, None),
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
        | DeskCommand::TurnOff { id }
        | DeskCommand::Delete { id } => (Some(id.clone()), None),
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

/// What the desk holds in memory about one workflow. The workflow itself is
/// read from the artifact library each time, so there is one copy of it.
struct Entry {
    record: DeskRecord,
    /// For **Undo** and **Redo** in this run. Never saved.
    history: EditHistory,
    /// The waiting suggestions, worked out against the workflow as it is.
    proposals: Vec<Proposal>,
    row: WorkflowRow,
}

/// Why a command did nothing.
enum Stop {
    /// The answer is no, with the reasons. Not a fault.
    Refused(DeskRefusal),
    /// Something could not be read or saved.
    Failed(String),
}

impl Stop {
    fn failed(message: &str) -> Self {
        Self::Failed(message.to_owned())
    }

    fn refused(asked: Asked, reason: &str) -> Self {
        Self::Refused(DeskRefusal::plain(asked, Proposer::Person, reason))
    }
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
    /// The actions a workflow may use. A way back made under one list of
    /// actions is not trusted under another, so a change of list forgets
    /// every way back (see [`Self::follow_catalogue`]).
    catalogue: ActionCatalogue,
    /// `None` until the saved workflows have been read.
    entries: Option<BTreeMap<WorkflowId, Entry>>,
}

impl Worker {
    async fn run(mut self, inbox: Receiver<Message>) {
        while let Ok(message) = inbox.recv().await {
            self.follow_catalogue();
            match message {
                Message::Command(command) => {
                    let (id, request_id) = named_in(&command);
                    if let Err(stop) = self.act(command).await {
                        self.emit(match stop {
                            Stop::Refused(refusal) => DeskEvent::Refused {
                                id,
                                request_id,
                                refusal,
                            },
                            Stop::Failed(message) => DeskEvent::Failed {
                                id,
                                request_id,
                                message,
                            },
                        })
                        .await;
                    }
                }
                Message::DeleteArtifact { id } => self.delete_artifact(id).await,
            }
        }
    }

    /// Takes up the list of actions as it is now. When it is not the list the
    /// ways back were made under, they are forgotten.
    fn follow_catalogue(&mut self) {
        let now = builtin_actions();
        if now == self.catalogue {
            return;
        }
        self.catalogue = now;
        for entry in self.entries.iter_mut().flat_map(BTreeMap::values_mut) {
            entry.history.clear();
        }
    }

    async fn emit(&self, event: DeskEvent) {
        let _ = self.events.send(Event::WorkflowDesk(event)).await;
    }

    async fn act(&mut self, command: DeskCommand) -> Result<(), Stop> {
        self.load().await?;
        match command {
            DeskCommand::List => {
                let workflows = self.rows();
                self.emit(DeskEvent::Listed { workflows }).await;
                Ok(())
            }
            DeskCommand::Open { id } => {
                let (artifact, working) = self.working(&id).await?;
                let view = self.view(&artifact, &working)?;
                self.emit(DeskEvent::Opened { view }).await;
                Ok(())
            }
            DeskCommand::CreateDraft {
                request_id,
                title,
                description,
                by,
            } => self.create(request_id, &title, &description, by).await,
            DeskCommand::ApplyEdits { id, edits, by } => self.edit(&id, edits, by).await,
            DeskCommand::AcceptProposal { id, proposal } => self.accept(&id, proposal).await,
            DeskCommand::DeclineProposal { id, proposal } => self.decline(&id, proposal).await,
            DeskCommand::Undo { id } => self.undo(&id).await,
            DeskCommand::Redo { id } => self.redo(&id).await,
            DeskCommand::KeepVersion { id } => self.keep_version(&id).await,
            DeskCommand::RestoreVersion { id, version } => self.restore(&id, version).await,
            DeskCommand::TurnOn { id, seen, by } => self.turn_on(&id, seen, by).await,
            DeskCommand::TurnOff { id } => self.turn_off(&id).await,
            DeskCommand::Delete { id } => self.delete(&id).await,
        }
    }

    // -----------------------------------------------------------------------
    // Reading
    // -----------------------------------------------------------------------

    /// Reads the saved workflows once. A failed read is tried again by the
    /// next command, so a store that was busy is not taken for an empty one.
    async fn load(&mut self) -> Result<(), Stop> {
        if self.entries.is_some() {
            return Ok(());
        }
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
                Ok(record) => record,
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
                    record,
                    history: EditHistory::default(),
                    proposals: Vec::new(),
                },
            );
            kept.push(artifact);
        }
        tracing::info!(workflows = entries.len(), not_ours, "saved workflows read");
        self.entries = Some(entries);
        for artifact in kept {
            let id = WorkflowId::new(artifact.id.clone());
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

    fn entry(&mut self, id: &WorkflowId) -> Result<&mut Entry, Stop> {
        self.entries
            .as_mut()
            .and_then(|entries| entries.get_mut(id))
            .ok_or_else(|| Stop::failed(GONE))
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

    /// The saved artifact of a workflow and its working copy, read now.
    async fn working(&mut self, id: &WorkflowId) -> Result<(Artifact, Definition), Stop> {
        self.entry(id)?;
        let artifact = self
            .artifacts
            .get(id.as_str())
            .await
            .filter(|found| found.kind == ArtifactKind::Workflow)
            .ok_or_else(|| Stop::failed(GONE))?;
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
            .ok_or_else(|| Stop::failed(GONE))?;
        let seen = view(
            &ViewParts {
                definition: working,
                record: &entry.record,
                versions: &artifact.versions,
                proposals: &entry.proposals,
                can_undo: entry.history.can_undo(),
                can_redo: entry.history.can_redo(),
                created_at: artifact.created_at,
                updated_at: artifact.updated_at,
            },
            &self.catalogue,
            &zone,
        );
        entry.row = WorkflowRow::of(&seen);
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
        self.entry(id)?.record = record;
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
        by: Proposer,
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
        if record.note_change(by) {
            self.write_record(id, record).await?;
        }
        let at = crate::now();
        let bytes = text.len();
        let artifact = self
            .change_artifact(id, &before.content, |artifact| {
                put_working(artifact, text, &definition.title, at);
            })
            .await?;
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

    // -----------------------------------------------------------------------
    // The commands
    // -----------------------------------------------------------------------

    async fn create(
        &mut self,
        request_id: u64,
        title: &str,
        description: &str,
        by: Proposer,
    ) -> Result<(), Stop> {
        if self.entries.as_ref().map_or(0, BTreeMap::len) >= MAX_WORKFLOWS {
            return Err(Stop::Refused(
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
            .map_err(|refusal| Stop::Refused(DeskRefusal::from_core(Asked::Create, by, refusal)))?
            .definition;
        let text = saved_text(&definition).map_err(|_| Stop::failed(NOT_SAVED))?;
        // The record first: an artifact is a workflow only when it has one,
        // so a workflow never exists without its "off".
        let mut record = DeskRecord::default();
        record.note_change(by);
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
                    record,
                    history: EditHistory::default(),
                    proposals: Vec::new(),
                },
            );
        }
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

    async fn edit(&mut self, id: &WorkflowId, edits: Vec<Edit>, by: Proposer) -> Result<(), Stop> {
        let (artifact, working) = self.working(id).await?;
        let waiting = self.entry(id)?.proposals.len();
        match decide(&working, &edits, by, waiting, &self.catalogue) {
            Decision::Refuse(refusal) => Err(Stop::Refused(refusal)),
            Decision::Apply(applied) => {
                let done = self
                    .commit(id, &artifact, *applied, by, Some(edits), None)
                    .await?;
                self.tell_changed(done, ChangeKind::Edited, by).await
            }
            // Nothing is changed. The edits are kept for the person to say
            // yes or no to.
            Decision::Wait(_) => {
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

    async fn accept(&mut self, id: &WorkflowId, proposal: ProposalId) -> Result<(), Stop> {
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
        let applied = apply_edits(&working, &stored.edits, &self.catalogue).map_err(|refusal| {
            Stop::Refused(DeskRefusal::from_core(
                Asked::AcceptProposal,
                Proposer::Person,
                refusal,
            ))
        })?;
        // The helper proposed it and the person said yes, so the version it
        // ends up in names the helper.
        let done = self
            .commit(
                id,
                &artifact,
                applied,
                Proposer::Helper,
                Some(stored.edits),
                Some(proposal),
            )
            .await?;
        let seen = self.view(&done.artifact, &done.definition)?;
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
            Ok(applied) => {
                self.commit(id, &artifact, applied, Proposer::Person, None, None)
                    .await
            }
            Err(refusal) => Err(Stop::Refused(DeskRefusal::from_core(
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
            Ok(applied) => {
                self.commit(id, &artifact, applied, Proposer::Person, None, None)
                    .await
            }
            Err(refusal) => Err(Stop::Refused(DeskRefusal::from_core(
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
        record.note_change(Proposer::Person);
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

    async fn turn_on(
        &mut self,
        id: &WorkflowId,
        seen: DefinitionHash,
        by: PersonAt,
    ) -> Result<(), Stop> {
        let (artifact, working) = self.working(id).await?;
        let hash = working.hash();
        let report = check(&working, &self.catalogue);
        let blockers = turn_on_blockers(&TurnOnFacts {
            report: &report,
            proposals_waiting: self.entry(id)?.proposals.len(),
            working: hash,
            seen: Some(seen),
        });
        if !blockers.is_empty() {
            let mut steps: Vec<StepId> = Vec::new();
            for step in report.errors().filter_map(|finding| finding.step.as_ref()) {
                if !steps.contains(step) {
                    steps.push(step.clone());
                }
            }
            return Err(Stop::Refused(DeskRefusal {
                asked: Asked::TurnOn,
                by: Proposer::Person,
                reasons: blockers,
                fix: None,
                steps,
                edit: None,
                kind: None,
            }));
        }
        let mut record = self.entry(id)?.record.clone();
        // The version goes into the artifact before the record says it is in
        // use, so what is in use can always be found.
        let (artifact, version) = self
            .keep(id, artifact, &working, &mut record, KeptWhy::TurnedOn)
            .await?;
        // Already on as exactly this: who turned it on, and when, stay as they are.
        let already = record.on
            && record
                .in_use
                .as_ref()
                .is_some_and(|in_use| in_use.hash == hash && in_use.version == version);
        if !already {
            record.turn_on(hash, version, by, crate::now());
            self.write_record(id, record).await?;
            tracing::info!(workflow = %id, version, "workflow turned on");
        }
        let seen = self.view(&artifact, &working)?;
        self.emit(DeskEvent::TurnedOn { view: seen }).await;
        Ok(())
    }

    /// Turning off needs only the record, so it works for a workflow whose
    /// saved file cannot be read.
    async fn turn_off(&mut self, id: &WorkflowId) -> Result<(), Stop> {
        let mut record = self.entry(id)?.record.clone();
        if record.on {
            record.turn_off();
            self.write_record(id, record).await?;
            tracing::info!(workflow = %id, "workflow turned off");
        }
        if let Ok((artifact, working)) = self.working(id).await {
            let seen = self.view(&artifact, &working)?;
            self.emit(DeskEvent::TurnedOff { view: seen }).await;
        } else {
            let entry = self.entry(id)?;
            entry.row.on = false;
            entry.row.changes_not_in_use = false;
            let workflows = self.rows();
            self.emit(DeskEvent::Listed { workflows }).await;
        }
        Ok(())
    }

    async fn delete(&mut self, id: &WorkflowId) -> Result<(), Stop> {
        if self.entry(id)?.record.on {
            return Err(Stop::Refused(
                DeskRefusal::plain(
                    Asked::Delete,
                    Proposer::Person,
                    "This workflow is on, and a workflow that is on is not deleted.",
                )
                .with_fix("Turn it off first."),
            ));
        }
        // The library's own delete: it is soft, and it tells the Artifacts page.
        self.artifacts.delete(id.as_str()).await;
        if self.artifacts.get(id.as_str()).await.is_some() {
            return Err(Stop::failed(NOT_DELETED));
        }
        if let Some(entries) = &mut self.entries {
            entries.remove(id);
        }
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
            Ok(()) if self.entry(&workflow).is_ok() => self.delete(&workflow).await,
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
        let (words, event) = match stop {
            Stop::Refused(refusal) => (
                refusal.words(),
                DeskEvent::Refused {
                    id: Some(workflow),
                    request_id: None,
                    refusal,
                },
            ),
            Stop::Failed(message) => (
                message.clone(),
                DeskEvent::Failed {
                    id: Some(workflow),
                    request_id: None,
                    message,
                },
            ),
        };
        self.emit(event).await;
        let _ = self
            .events
            .send(Event::Artifacts(ArtifactEvent::Error(words)))
            .await;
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
        changes_not_in_use: false,
        proposal_waiting: !record.proposals.is_empty(),
        ready: false,
        created_at: artifact.created_at,
        updated_at: artifact.updated_at,
        problem,
    }
}

#[cfg(test)]
mod tests {
    use sovra_core::workflows::{SequenceRef, Slot, Step, WaitFor, WaitStep};

    use super::*;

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

    /// The built-in list never changes while Sovra runs, so this starts the
    /// worker under another list, as a later Sovra with actions from plugins
    /// would find itself after one was added.
    #[test]
    fn a_change_of_the_list_of_actions_forgets_every_way_back() {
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
            events,
            catalogue: ActionCatalogue::default(),
            entries: Some(BTreeMap::from([(
                id.clone(),
                Entry {
                    row: unread_row(&artifact, &record, None),
                    record,
                    history,
                    proposals: Vec::new(),
                },
            )])),
        };
        let can_undo = |worker: &mut Worker| {
            worker
                .entry(&id)
                .is_ok_and(|entry| entry.history.can_undo())
        };
        assert!(can_undo(&mut worker));

        worker.follow_catalogue();
        assert!(!can_undo(&mut worker), "made under another list of actions");
        assert_eq!(worker.catalogue, builtin_actions());

        // Under the same list, nothing is forgotten.
        let (edits, applied) = one_change(&draft);
        if let Ok(entry) = worker.entry(&id) {
            entry.history.record(edits, applied.reverse);
        }
        worker.follow_catalogue();
        assert!(can_undo(&mut worker));
    }
}
