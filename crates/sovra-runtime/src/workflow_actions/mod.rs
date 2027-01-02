//! Carries out what a workflow does, behind the core [`ActionRunner`] port.
//!
//! [`Runners`] is what the driver is given. It hands each step to the runner that
//! carries it out: a step that uses a connected app to [`connected`], and every
//! action of Sovra's own to the runner that names it. This file is the runner of
//! the thirteen built-in ones. **Another kind of action is a file of its own beside
//! this one, with its runner, and one more [`Runners::with`] in `crate::run`.**
//!
//! A workflow step that says "move this file into that folder" is, through
//! this module, a file that is moved, and nothing else. Each action goes to
//! the part of Sovra that already owns its place:
//!
//! - a notification to the inbox ([`crate::notifications`]);
//! - a line to the one ordered owner of saved chats ([`crate::chat_history`]);
//! - a note to the artifact library ([`crate::artifacts`]);
//! - the seven file actions to the [`WorkflowFiles`] port, on a thread that
//!   may block;
//! - the two questions to the AI to the one chosen for chats (`ask_ai.rs`).
//!
//! Every call ends in one of three answers and never in an error: it
//! happened, it did not happen, or nobody can tell. No call outlasts its
//! deadline. Nothing here logs a title, a line, a note, a name or a location:
//! only which action, under which key, and how it ended.
//!
//! The runtime builds one at start-up, when the composition root hands it
//! what carries out the file actions, and gives it to the workflow driver as
//! an `Arc<dyn ActionRunner>` (`crate::workflow_runs`).

mod ask_ai;
mod connected;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use sovra_core::Timestamp;
use sovra_core::artifacts::{Artifact, ArtifactDraft, ArtifactKind, ArtifactSource};
use sovra_core::chat_group::FromGroup;
use sovra_core::notifications::{Posted, workflow_notice};
use sovra_core::workflow_chat::{
    WORKFLOW_WRITER, lines_stay_apart, said_line_id, workflow_chat_id, workflow_chat_line,
};
use sovra_core::workflow_files::{
    CallWatch, StoppedWhen, WorkflowFiles, inputs_refused, is_held_to_its_file,
};
use sovra_core::workflows::{
    ActionCall, ActionName, ActionOutcome, ActionRunner, ActionSpec, AiAnswers, BuiltinAction,
    Covered, FilesSeen, RepeatKey, RunId, Value, WorkflowId, connected_tool, in_quotes,
};

pub(crate) use ask_ai::{ChosenForChats, QuestionsToAi};

use crate::artifacts::{ArtifactRuntime, NotKept};
use crate::chat_history::NotSaid;
use crate::notifications::NotificationPoster;
use crate::workflow_talk::{Saying, WorkflowTalk};

pub(crate) use connected::ConnectedRunner;

const NO_TIME_LEFT: &str = "The time this step was given had run out before it started.";
const CANNOT_ASK: &str = "This action has no way to ask whether it already happened.";
/// What a call of a trial run is told when it would do anything but read.
const ONLY_TRIED: &str = "This was only a test run, so Sovra did not change anything.";
/// What a trial run is told when it asks whether a call already happened.
const ONLY_TRIED_NOTHING_TO_FIND: &str =
    "This was only a test run, so Sovra changed nothing and has nothing to look for.";

/// Every runner there is, as the one the driver is given.
pub(crate) struct Runners {
    apps: ConnectedRunner,
    own: BTreeMap<ActionName, Arc<dyn ActionRunner>>,
}

impl Runners {
    pub(crate) const fn new(apps: ConnectedRunner) -> Self {
        Self {
            apps,
            own: BTreeMap::new(),
        }
    }

    /// Has `runner` carry out every action it names.
    #[must_use]
    pub(crate) fn with(mut self, runner: &Arc<dyn ActionRunner>) -> Self {
        for action in runner.actions() {
            self.own.insert(action, Arc::clone(runner));
        }
        self
    }

    /// The runner of `action`, or `None` when nothing carries it out.
    fn of(&self, action: &ActionName) -> Option<&dyn ActionRunner> {
        if connected_tool(action).is_some() {
            return Some(&self.apps);
        }
        self.own.get(action).map(AsRef::as_ref)
    }
}

/// Nothing of Sovra's carries out `action`.
fn nobody_does(action: &ActionName) -> ActionOutcome {
    did_not_happen(format!(
        "Sovra has nothing that does {}.",
        in_quotes(action.as_str())
    ))
}

#[async_trait]
impl ActionRunner for Runners {
    fn actions(&self) -> Vec<ActionName> {
        self.own.keys().cloned().collect()
    }

    async fn carry_out(&self, call: &ActionCall) -> ActionOutcome {
        match self.of(&call.action) {
            Some(runner) => runner.carry_out(call).await,
            None => nobody_does(&call.action),
        }
    }

    async fn already_happened(&self, call: &ActionCall) -> ActionOutcome {
        match self.of(&call.action) {
            Some(runner) => runner.already_happened(call).await,
            None => nobody_does(&call.action),
        }
    }

    fn give_up(&self, call: &ActionCall) {
        if let Some(runner) = self.of(&call.action) {
            runner.give_up(call);
        }
    }

    async fn clear_away(&self, call: &ActionCall) {
        if let Some(runner) = self.of(&call.action) {
            runner.clear_away(call).await;
        }
    }

    async fn look_at(&self, covers: &Covered, deadline: Timestamp) -> Option<FilesSeen> {
        self.of(&covers.action)?.look_at(covers, deadline).await
    }
}

/// Whether an action only looks: it reads on this computer, or asks the AI, which has
/// nothing to act with. The only kind a trial run may have carried out.
///
/// This is the runner's own knowledge of each action it carries out, written
/// out one by one. It does not go by what a call says of itself, so a call
/// that claims to be a read and names an action that changes something is
/// still refused. A new built-in action does not compile until it is placed
/// here.
const fn only_looks(action: BuiltinAction) -> bool {
    match action {
        BuiltinAction::FilesList
        | BuiltinAction::FilesReadText
        | BuiltinAction::AiAnswer
        | BuiltinAction::AiYesNo => true,
        BuiltinAction::NotifyShow
        | BuiltinAction::ChatSay
        | BuiltinAction::NoteSave
        | BuiltinAction::NoteRemove
        | BuiltinAction::FilesCopy
        | BuiltinAction::FilesRemoveCopy
        | BuiltinAction::FilesMove
        | BuiltinAction::FilesMoveBack
        | BuiltinAction::FilesMakeFolder => false,
    }
}

/// Finds what a workflow is called, for the title of its own chat and of the
/// notices it posts.
type Titles = Arc<dyn Fn(&WorkflowId) -> Option<String> + Send + Sync>;

/// The runner of every built-in action.
///
/// One is shared by every run. It holds no secret and no connection. Every built-in
/// action stays on this computer, except that a question to the AI goes where the AI is.
///
/// It is built only inside this crate, from the inbox, the saved chats and
/// the artifact library the runtime already owns, and handed on as an
/// `Arc<dyn ActionRunner>`.
pub struct BuiltinActionRunner {
    notifications: NotificationPoster,
    talk: WorkflowTalk,
    notes: ArtifactRuntime,
    files: Arc<dyn WorkflowFiles>,
    ai: Arc<dyn QuestionsToAi>,
    titles: Titles,
    now: fn() -> Timestamp,
}

impl std::fmt::Debug for BuiltinActionRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuiltinActionRunner")
            .finish_non_exhaustive()
    }
}

impl BuiltinActionRunner {
    /// `notifications` posts to the inbox, `talk` adds lines to saved chats,
    /// `notes` is the artifact library, and `files` carries out the file
    /// actions (the composition root supplies the one over local disks).
    pub(crate) fn new(
        notifications: NotificationPoster,
        talk: WorkflowTalk,
        notes: ArtifactRuntime,
        files: Arc<dyn WorkflowFiles>,
    ) -> Self {
        Self {
            notifications,
            talk,
            notes,
            files,
            ai: Arc::new(ask_ai::NoAi),
            titles: Arc::new(|_| None),
            now: crate::now,
        }
    }

    /// Gives it the AI that a workflow's questions go to. Without this, a step that asks
    /// the AI says that there is none.
    #[must_use]
    pub(crate) fn with_ai(mut self, ai: Arc<dyn QuestionsToAi>) -> Self {
        self.ai = ai;
        self
    }

    /// Lets a workflow's own chat, and the notices it posts, be called what
    /// the workflow is called. Without this every such chat is called
    /// "Workflow", and a notice says it is from one of the workflows.
    #[must_use]
    pub(crate) fn with_titles(
        mut self,
        titles: impl Fn(&WorkflowId) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.titles = Arc::new(titles);
        self
    }
}

/// The id a note is saved under. It is made from the call's key, so the same
/// save made twice is one note.
fn note_id(key: &RepeatKey) -> String {
    format!("workflow-note-{key}")
}

/// What a note's record holds to say which run saved it.
fn saved_by(run: &RunId) -> String {
    format!("workflow-run:{run}")
}

fn did_not_happen(reason: impl Into<String>) -> ActionOutcome {
    ActionOutcome::DidNotHappen {
        reason: reason.into(),
    }
}

fn cannot_tell(reason: impl Into<String>) -> ActionOutcome {
    ActionOutcome::CannotTell {
        reason: reason.into(),
    }
}

/// A text input, already checked against what the action takes.
fn text<'a>(call: &'a ActionCall, name: &str) -> &'a str {
    match call.inputs.get(name) {
        Some(Value::Text(text)) => text,
        Some(Value::Number(_) | Value::YesNo(_) | Value::List(_) | Value::Record(_)) | None => "",
    }
}

fn nothing() -> Value {
    Value::record([])
}

/// Tells a worker to stop as soon as nobody waits for it any more, however
/// that came about: its time was over, or the run was stopped.
struct NobodyWaits(Arc<CallWatch>);

impl Drop for NobodyWaits {
    fn drop(&mut self) {
        self.0.stop();
    }
}

impl BuiltinActionRunner {
    /// How long is left until `deadline`, or `None` when it has passed.
    fn time_left(&self, deadline: Timestamp) -> Option<Duration> {
        let left = deadline.0.saturating_sub((self.now)().0);
        u64::try_from(left)
            .ok()
            .filter(|left| *left > 0)
            .map(Duration::from_millis)
    }

    async fn carry_out_checked(&self, call: &ActionCall) -> ActionOutcome {
        let Some(action) = BuiltinAction::named(&call.action) else {
            return nobody_does(&call.action);
        };
        // A trial run changes nothing. The journal and the driver already
        // keep a trial to reads; this holds the same line by what the runner
        // itself knows of the action, before anything else is looked at, so
        // nothing a trial hands over can reach the inbox, a chat, a note or
        // a file that is written.
        if call.trial && !only_looks(action) {
            return did_not_happen(ONLY_TRIED);
        }
        let spec = action.spec();
        // The journal checked this call before it was written down. It is
        // checked again here as if nobody had.
        if let Some(reason) = inputs_refused(&spec, &call.inputs) {
            return did_not_happen(reason);
        }
        let Some(time_left) = self.time_left(call.deadline) else {
            return did_not_happen(NO_TIME_LEFT);
        };
        match action {
            BuiltinAction::NotifyShow => self.notify(call, &spec, time_left).await,
            BuiltinAction::ChatSay => self.say(call, &spec, time_left).await,
            BuiltinAction::NoteSave => self.save_note(call, &spec, time_left).await,
            BuiltinAction::NoteRemove => self.remove_note(call, &spec, time_left).await,
            BuiltinAction::FilesList
            | BuiltinAction::FilesReadText
            | BuiltinAction::FilesCopy
            | BuiltinAction::FilesRemoveCopy
            | BuiltinAction::FilesMove
            | BuiltinAction::FilesMoveBack
            | BuiltinAction::FilesMakeFolder => self.in_files(call, time_left).await,
            BuiltinAction::AiAnswer => {
                self.ask_the_ai(call, &spec, AiAnswers::InWords, time_left)
                    .await
            }
            BuiltinAction::AiYesNo => {
                self.ask_the_ai(call, &spec, AiAnswers::WithYesOrNo, time_left)
                    .await
            }
        }
    }

    /// `notify.show`: one item in Sovra's notifications, also shown by the
    /// computer's own when Sovra is not the window in front.
    async fn notify(
        &self,
        call: &ActionCall,
        spec: &ActionSpec,
        time_left: Duration,
    ) -> ActionOutcome {
        // Which workflow says it is Sovra's to say, and not the step's.
        let name = (self.titles)(&call.workflow).unwrap_or_default();
        let notification = workflow_notice(
            &call.workflow,
            &call.key,
            &name,
            text(call, "title"),
            text(call, "text"),
            (self.now)(),
        );
        let Some(heard) = self.notifications.post(notification) else {
            return did_not_happen(
                "Sovra's notifications are not taking anything in right now, so this one was not \
                 shown.",
            );
        };
        match tokio::time::timeout(time_left, heard).await {
            // New, or the same words again: either way it is there once.
            Ok(Ok(Posted::Fresh | Posted::Unchanged)) => ActionOutcome::happened(spec, nothing()),
            Ok(Err(_)) => cannot_tell(
                "Sovra's notifications stopped before they said whether this one was shown.",
            ),
            Err(_) => cannot_tell(
                "The time this step was given ran out before Sovra's notifications said whether \
                 this one was shown.",
            ),
        }
    }

    /// `chat.say`: one line in the chat the run talks in, written as the
    /// workflow and not as the person or a helper.
    async fn say(
        &self,
        call: &ActionCall,
        spec: &ActionSpec,
        time_left: Duration,
    ) -> ActionOutcome {
        let now = (self.now)();
        // Which chat, how a workflow's own one starts and how its lines are
        // marked are the core's rules, so a screen finds the one this writes
        // into.
        let words = lines_stay_apart(text(call, "text"));
        let line = workflow_chat_line(
            &call.workflow,
            said_line_id(&call.run, &call.key),
            words,
            now,
        );
        let title = (self.titles)(&call.workflow).unwrap_or_default();
        let saying = self.talk.say(Saying {
            workflow: call.workflow.clone(),
            title,
            started_from: call.chat.clone(),
            line,
            under: None,
            at: now,
        });
        let written = async {
            match saying.await {
                Some(heard) => Some(heard.await),
                None => None,
            }
        };
        match tokio::time::timeout(time_left, written).await {
            // New, or there already from a try before: either way it is
            // written once.
            Ok(Some(Ok(Ok(_)))) => ActionOutcome::happened(spec, nothing()),
            Ok(None) => did_not_happen(
                "Sovra's chats are not taking anything in right now, so the line was not written.",
            ),
            Ok(Some(Ok(Err(NotSaid::NowhereToKeep)))) => did_not_happen(
                "Sovra has nowhere to keep chats on this computer right now, so the line was not \
                 written.",
            ),
            Ok(Some(Ok(Err(NotSaid::CouldNotOpen | NotSaid::NothingToFollow)))) => did_not_happen(
                "Sovra could not open the chat this belongs in, so the line was not written.",
            ),
            Ok(Some(Ok(Err(NotSaid::NotConfirmed)))) => {
                cannot_tell("Sovra could not confirm that the line was written into the chat.")
            }
            Ok(Some(Err(_))) => {
                cannot_tell("Sovra's chats stopped before they said whether the line was written.")
            }
            Err(_) => cannot_tell(
                "The time this step was given ran out before Sovra's chats said whether the line \
                 was written.",
            ),
        }
    }

    /// `note.save`: a note under Artifacts, recorded as saved by this run.
    async fn save_note(
        &self,
        call: &ActionCall,
        spec: &ActionSpec,
        time_left: Duration,
    ) -> ActionOutcome {
        // What the workflow can hold of a group's notes, its note can hold too. Of one
        // that was deleted while it ran, nobody can say what that is.
        let workflow = self.notes.get(call.workflow.as_str()).await;
        let from_group = match workflow {
            Some(workflow) => workflow.source.from_group,
            None => Some(Box::new(FromGroup::unknown(call.workflow.as_str()))),
        };
        let draft = ArtifactDraft {
            title: text(call, "title").to_owned(),
            kind: ArtifactKind::Note,
            language: String::new(),
            content: text(call, "text").to_owned(),
            source: ArtifactSource {
                // The note is traced back to the workflow's own chat.
                session_id: workflow_chat_id(&call.workflow),
                message_id: saved_by(&call.run),
                author: WORKFLOW_WRITER.to_owned(),
                shared_from: String::new(),
                from_group,
            },
        };
        let id = note_id(&call.key);
        let saving = self.notes.save_once(&id, draft);
        match tokio::time::timeout(time_left, saving).await {
            Ok(Ok(note)) => {
                ActionOutcome::happened(spec, Value::record([("note", Value::text(note.id))]))
            }
            Ok(Err(NotKept::CouldNotOpen)) => {
                did_not_happen("Your saved work could not be opened, so the note was not saved.")
            }
            Ok(Err(NotKept::NotTheirs | NotKept::Refused(_))) => did_not_happen(
                "Something that is not a note is already saved where this note would go, so the \
                 note was not saved.",
            ),
            Ok(Err(NotKept::NotConfirmed)) => {
                cannot_tell("Sovra could not confirm that the note was saved.")
            }
            Err(_) => cannot_tell(
                "The time this step was given ran out while the note was being saved, so Sovra \
                 cannot tell whether it was.",
            ),
        }
    }

    /// `note.remove`: the soft delete of a note, and only of a note this run
    /// saved.
    async fn remove_note(
        &self,
        call: &ActionCall,
        spec: &ActionSpec,
        time_left: Duration,
    ) -> ActionOutcome {
        let id = text(call, "note");
        let by_this_run = saved_by(&call.run);
        let removing = self.notes.remove_own(id, |saved: &Artifact| {
            let title = &saved.title;
            if saved.kind != ArtifactKind::Note || saved.source.message_id != by_this_run {
                return Err(format!(
                    "Sovra did not remove {}, because this run did not save it.",
                    in_quotes(title)
                ));
            }
            // An edit of any kind moves this on: the note is no longer only
            // what the run saved, and removing it would take the person's
            // own work with it.
            if saved.updated_at != saved.created_at || !saved.versions.is_empty() {
                return Err(format!(
                    "Sovra did not remove {}, because it has been changed since this \
                     run saved it.",
                    in_quotes(title)
                ));
            }
            Ok(())
        });
        match tokio::time::timeout(time_left, removing).await {
            // Removed now, or already gone: both are "removed".
            Ok(Ok(())) => ActionOutcome::happened(spec, nothing()),
            Ok(Err(NotKept::Refused(reason))) => did_not_happen(reason),
            // Only a save can meet something of another kind under its id.
            Ok(Err(NotKept::NotTheirs)) => {
                did_not_happen("Sovra did not remove that, because this run did not save it.")
            }
            Ok(Err(NotKept::CouldNotOpen)) => {
                did_not_happen("Your saved work could not be opened, so the note was not removed.")
            }
            Ok(Err(NotKept::NotConfirmed)) => {
                cannot_tell("Sovra could not confirm that the note was removed.")
            }
            Err(_) => cannot_tell(
                "The time this step was given ran out while the note was being removed, so \
                 Sovra cannot tell whether it was.",
            ),
        }
    }

    /// The seven file actions. A disk is read and written on a thread that
    /// may block, and this waits for it no longer than the call's time.
    async fn in_files(&self, call: &ActionCall, time_left: Duration) -> ActionOutcome {
        let watch = Arc::new(CallWatch::new());
        let work = tokio::task::spawn_blocking({
            let files = Arc::clone(&self.files);
            let call = call.clone();
            let watch = Arc::clone(&watch);
            move || files.carry_out(&call, &watch)
        });
        match tokio::time::timeout(time_left, work).await {
            Ok(Ok(outcome)) => outcome,
            // The worker cannot be stopped from here. What can be known is
            // whether it had begun to change anything, and it is told to
            // change nothing more that it can still take back.
            Ok(Err(_)) => match watch.stop() {
                StoppedWhen::BeforeAnyChange => {
                    did_not_happen("Sovra's work on the files stopped before anything was changed.")
                }
                StoppedWhen::AfterChangesBegan => cannot_tell(
                    "Sovra's work on the files stopped part-way, so it cannot tell how far it got.",
                ),
            },
            Err(_) => match watch.stop() {
                StoppedWhen::BeforeAnyChange => did_not_happen(
                    "The time this step was given ran out before anything was changed.",
                ),
                StoppedWhen::AfterChangesBegan => cannot_tell(
                    "The time this step was given ran out while Sovra was working on the files, \
                     so it cannot tell yet how far it got.",
                ),
            },
        }
    }

    /// Whether the note a `note.save` call would have saved is there.
    async fn note_saved(&self, call: &ActionCall, spec: &ActionSpec) -> ActionOutcome {
        match self.notes.get(&note_id(&call.key)).await {
            Some(note) if note.kind == ArtifactKind::Note => {
                ActionOutcome::happened(spec, Value::record([("note", Value::text(note.id))]))
            }
            // Not there now. It may never have been saved, and it may have
            // been saved and removed since: Sovra keeps no list of the keys
            // it has saved notes under.
            Some(_) | None => cannot_tell(
                "Sovra cannot find a note this step saved. It may not have been saved, or it may \
                 have been removed since.",
            ),
        }
    }
}

/// One line for the log about how a call ended: which action, under which
/// key, and which of the three answers. Never what was in it.
fn log(call: &ActionCall, asked_afterwards: bool, outcome: &ActionOutcome) {
    let ended = match outcome {
        ActionOutcome::Happened { .. } => "happened",
        ActionOutcome::DidNotHappen { .. } => "did not happen",
        ActionOutcome::CannotTell { .. } => "cannot tell",
    };
    tracing::info!(
        action = %call.action,
        key = %call.key,
        run = %call.run,
        asked_afterwards,
        ended,
        "workflow action"
    );
}

#[async_trait]
impl ActionRunner for BuiltinActionRunner {
    fn actions(&self) -> Vec<ActionName> {
        BuiltinAction::ALL
            .into_iter()
            .map(BuiltinAction::action_name)
            .collect()
    }

    async fn carry_out(&self, call: &ActionCall) -> ActionOutcome {
        let outcome = self.carry_out_checked(call).await;
        log(call, false, &outcome);
        outcome
    }

    async fn look_at(&self, covers: &Covered, deadline: Timestamp) -> Option<FilesSeen> {
        // Answered from what the action is, before any thread is asked for:
        // a question about anything else waits for nothing.
        if !BuiltinAction::named(&covers.action).is_some_and(is_held_to_its_file) {
            return None;
        }
        let Some(time_left) = self.time_left(deadline) else {
            return Some(FilesSeen::NOT_READ);
        };
        let watch = Arc::new(CallWatch::new());
        let _until_then = NobodyWaits(Arc::clone(&watch));
        let look = tokio::task::spawn_blocking({
            let files = Arc::clone(&self.files);
            let covers = covers.clone();
            move || files.look(&covers, &watch)
        });
        match tokio::time::timeout(time_left, look).await {
            Ok(Ok(seen)) => seen,
            Ok(Err(_)) | Err(_) => Some(FilesSeen::NOT_READ),
        }
    }

    async fn clear_away(&self, call: &ActionCall) {
        if call.trial {
            return;
        }
        match BuiltinAction::named(&call.action) {
            Some(
                BuiltinAction::FilesCopy | BuiltinAction::FilesMove | BuiltinAction::FilesMoveBack,
            ) => {}
            // None of these writes a file in a person's folder.
            None
            | Some(
                BuiltinAction::NotifyShow
                | BuiltinAction::ChatSay
                | BuiltinAction::NoteSave
                | BuiltinAction::NoteRemove
                | BuiltinAction::FilesList
                | BuiltinAction::FilesReadText
                | BuiltinAction::FilesRemoveCopy
                | BuiltinAction::FilesMakeFolder
                | BuiltinAction::AiAnswer
                | BuiltinAction::AiYesNo,
            ) => return,
        }
        let clearing = tokio::task::spawn_blocking({
            let files = Arc::clone(&self.files);
            let call = call.clone();
            move || files.clear_away(&call)
        });
        if clearing.await.is_err() {
            tracing::warn!(key = %call.key, "clearing up after a workflow step stopped half-way");
        }
    }

    async fn already_happened(&self, call: &ActionCall) -> ActionOutcome {
        // A trial run had nothing changed for it, so there is nothing to
        // find, and nothing is opened to look.
        if call.trial {
            let outcome = cannot_tell(ONLY_TRIED_NOTHING_TO_FIND);
            log(call, true, &outcome);
            return outcome;
        }
        let outcome = match BuiltinAction::named(&call.action) {
            Some(BuiltinAction::NoteSave) => {
                self.note_saved(call, &BuiltinAction::NoteSave.spec()).await
            }
            // An action nobody has described cannot be asked about. Each of
            // those named here is safe to do again under the same key,
            // so a driver does that and never needs to ask.
            None
            | Some(
                BuiltinAction::NotifyShow
                | BuiltinAction::ChatSay
                | BuiltinAction::NoteRemove
                | BuiltinAction::AiAnswer
                | BuiltinAction::AiYesNo,
            ) => cannot_tell(CANNOT_ASK),
            Some(
                BuiltinAction::FilesList
                | BuiltinAction::FilesReadText
                | BuiltinAction::FilesCopy
                | BuiltinAction::FilesRemoveCopy
                | BuiltinAction::FilesMove
                | BuiltinAction::FilesMoveBack
                | BuiltinAction::FilesMakeFolder,
            ) => {
                let asked = tokio::task::spawn_blocking({
                    let files = Arc::clone(&self.files);
                    let call = call.clone();
                    move || files.already_happened(&call)
                });
                asked.await.unwrap_or_else(|_| {
                    cannot_tell("Sovra's look at the files stopped before it had an answer.")
                })
            }
        };
        log(call, true, &outcome);
        outcome
    }
}
