//! Owned training actor.
//!
//! One task owns the run, its saved files and the model library. The learning
//! itself happens on blocking tasks the actor owns: a run trains in short
//! slices, and between two slices the actor answers commands and the group, so
//! Pause takes effect within one round and a chat turn is never kept waiting.
//!
//! - `run`: starting, slices, checkpoints, pause, stop and finishing.
//! - `library`: finished models on disk, trying one out, sharing one.
//! - `grid`: the group's side: serving work for a shared run, helping another.
//! - `auto`: finding a shared run to help when the person allows it.
//! - `delivery`: giving finished models to the group, and receiving them.
//! - `outlets`: copies of finished models in a storage bucket and in Ollama.
//! - `storage`: file names and bounded readers.
//! - `knowledge`: reading what is marked OK to train on, and the pool folder.
//! - `tune`: downloading real AI models, teaching them, and talking to them.
use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

use async_channel::{Receiver, Sender};
use sovra_core::{
    Event,
    group::DeviceId,
    training::{
        HardwareInfo, ModelId, ModelOutlets, TrainingCommand, TrainingEngine, TrainingEvent,
        TrainingPhase, TrainingSession, TrainingState, WordsOf, tune::TuneEngine,
    },
};
use tokio::task::{JoinError, JoinHandle, JoinSet};

mod auto;
mod delivery;
mod grid;
mod knowledge;
mod library;
mod outlets;
mod run;
mod storage;
mod tune;
pub(crate) use grid::PeerInbox;
pub(crate) use knowledge::MarkedKnowledge;

/// How often the page is told about progress while a run trains.
const PUBLISH_EVERY_MS: u64 = 250;
/// How often the actor looks at things nothing else wakes it for while it trains,
/// teaches, helps or fetches.
const TICK: Duration = Duration::from_millis(250);
/// The same while it does none of that. All that can come up then is a group that
/// asks for help or offers a model, and both already wait far longer than this.
const RESTING_TICK: Duration = Duration::from_secs(2);

/// The composition root supplies both the implementation and its storage location.
pub struct TrainingConfig {
    pub engine: Arc<dyn TrainingEngine>,
    pub directory: PathBuf,
    /// Sends finished models to a storage bucket and to Ollama when the person
    /// asks. `None` leaves both switched off and unavailable.
    pub outlets: Option<Arc<dyn ModelOutlets>>,
    /// Teaches real AI models downloaded from the curated list. `None` hides
    /// that part of the page.
    pub tuner: Option<Arc<dyn TuneEngine>>,
}

impl std::fmt::Debug for TrainingConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrainingConfig").finish_non_exhaustive()
    }
}

pub(crate) struct TrainingRuntime {
    commands: Sender<Option<TrainingCommand>>,
    /// Where marked knowledge is read from; set once the memory store is open.
    knowledge: Arc<std::sync::OnceLock<MarkedKnowledge>>,
    task: JoinHandle<()>,
}

impl TrainingRuntime {
    pub(crate) fn start(
        config: Option<TrainingConfig>,
        events: Sender<Event>,
        groups: crate::groups::GroupTraining,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (commands, incoming) = async_channel::unbounded();
        let (inbox, peers) = PeerInbox::new();
        groups.attach(inbox);
        let knowledge = Arc::new(std::sync::OnceLock::new());
        let reader = knowledge.clone();
        let task = handle.spawn(async move {
            let mut actor = Actor::new(config, events, groups);
            actor.knowledge = reader;
            actor.run(incoming, peers).await;
        });
        Self {
            commands,
            knowledge,
            task,
        }
    }

    /// Gives training the places marked knowledge is read from. Only the
    /// first call counts.
    pub(crate) fn attach_knowledge(&self, knowledge: MarkedKnowledge) {
        let _ = self.knowledge.set(knowledge);
    }

    pub(crate) fn send(&self, command: TrainingCommand) {
        // The channel has no limit, so this only fails once the runtime is
        // stopping and nothing can act on the command any more.
        if self.commands.try_send(Some(command)).is_err() {
            tracing::warn!("a training command arrived after training had stopped");
        }
    }

    pub(crate) async fn stop(self) {
        let _ = self.commands.send(None).await;
        let _ = self.task.await;
    }
}

/// What to do with the run once the slice that is out comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Continue,
    Pause,
    Stop,
}

/// How the current run ended, kept beside it on disk.
#[derive(Debug, Clone, Copy, Default)]
struct Ending {
    /// The run ended before its last round: Stop, or it stopped improving.
    stopped: bool,
    /// The library model the run was saved as.
    exported: Option<ModelId>,
}

struct Actor {
    config: Option<TrainingConfig>,
    events: Sender<Event>,
    state: TrainingState,
    storage_lock: Option<std::fs::File>,
    clock: std::time::Instant,
    groups: crate::groups::GroupTraining,

    /// The run, while no slice has it.
    session: Option<Box<dyn TrainingSession>>,
    /// The run's file inside the training folder.
    filename: Option<String>,
    /// The blocking task that has the run right now.
    slice: Option<JoinHandle<run::Slice>>,
    /// Asks the slice to hand the run back after its current round.
    halt: Arc<AtomicBool>,
    wanted: Wanted,
    /// Rounds have been done that are not on disk yet.
    dirty: bool,
    saved_ms: u64,
    /// Time between checkpoints, kept well above what one costs to write.
    save_every_ms: u64,
    published_ms: u64,
    /// Progress changed since the page was last told.
    unpublished: bool,
    ending: Ending,
    /// Which groups' words the run can hold, and so the model it makes.
    words: WordsOf,
    /// The saved run could not be reopened at start. Do not retry on every Load.
    unreadable: bool,
    /// Whether the keychain holds the bucket's secret key, once it has been
    /// asked. Only saving or forgetting the bucket changes the answer, so the
    /// keychain is not asked again each time the page opens (it can be slow,
    /// or prompt, and the key itself is not needed to show a tick).
    bucket_key_known: Option<bool>,

    /// Group requests that need the run while a slice has it.
    waiting: VecDeque<grid::PeerWork>,
    /// Helpers holding a work packet of this run, and when each took it.
    leases: BTreeMap<DeviceId, u64>,
    /// Rounds each helper has given this run.
    peer_rounds: BTreeMap<DeviceId, u32>,
    /// Packets each helper took in a row without returning one, and when it
    /// may next be given another once that reaches the limit.
    unanswered: BTreeMap<DeviceId, (u32, u64)>,
    help_task: Option<JoinHandle<grid::HelpOutcome>>,
    help_cancel: Arc<AtomicBool>,
    help_after: u64,
    /// What "Help the group train" has this computer doing by itself.
    auto: auto::AutoHelp,
    /// Looking for a shared run among the group's computers.
    scout_task: Option<JoinHandle<auto::Scouted>>,
    scout_after: u64,
    scout_round: u32,
    /// Computers on a Sovra that does not know the newer questions, and when
    /// each may be asked again.
    too_old: BTreeMap<DeviceId, u64>,

    /// Asking the group's computers which finished models they offer.
    poll_task: Option<JoinHandle<delivery::Polled>>,
    poll_after: u64,
    poll_round: u32,
    /// The one model being fetched from the group right now.
    fetch_task: Option<JoinHandle<delivery::Fetched>>,
    /// Offered models still to fetch, oldest hint first.
    offered: VecDeque<delivery::Offer>,
    /// Models that could not be taken, and when each may be tried again.
    declined: BTreeMap<ModelId, delivery::Declined>,
    /// The model file last served to the group, kept briefly so a model that
    /// leaves in several parts is read once.
    served: Option<delivery::Served>,
    /// Small owned sends: telling the group about a model, saying "received".
    chores: JoinSet<()>,
    chore_gate: Arc<tokio::sync::Semaphore>,

    hardware_task: Option<JoinHandle<HardwareInfo>>,
    trial_task: Option<JoinHandle<Result<String, String>>>,
    trial_seed: u64,
    /// Copies of finished models on their way to the bucket or to Ollama.
    outlet_tasks: JoinSet<outlets::Sent>,
    /// Where marked knowledge is read from, once it is attached.
    knowledge: Arc<std::sync::OnceLock<MarkedKnowledge>>,
    /// Reading the marked knowledge, or writing it out for a pool.
    knowledge_task: Option<JoinHandle<Result<knowledge::Done, String>>>,
    /// Teaching real AI models.
    tune: tune::Tuner,
}

/// Waits for an owned task if there is one, and forgets it once it is done.
/// With no task it never completes, so a `select!` arm on it stays quiet.
async fn joined<T>(task: &mut Option<JoinHandle<T>>) -> Result<T, JoinError> {
    match task {
        Some(handle) => {
            let result = handle.await;
            *task = None;
            result
        }
        None => std::future::pending().await,
    }
}

impl Actor {
    fn new(
        config: Option<TrainingConfig>,
        events: Sender<Event>,
        groups: crate::groups::GroupTraining,
    ) -> Self {
        let tuner = config.as_ref().and_then(|config| config.tuner.clone());
        Self {
            config,
            events,
            state: TrainingState::default(),
            storage_lock: None,
            clock: std::time::Instant::now(),
            groups,
            session: None,
            filename: None,
            slice: None,
            halt: Arc::new(AtomicBool::new(false)),
            wanted: Wanted::Continue,
            dirty: false,
            saved_ms: 0,
            save_every_ms: run::MIN_SAVE_EVERY_MS,
            published_ms: 0,
            unpublished: false,
            ending: Ending::default(),
            words: WordsOf::default(),
            unreadable: false,
            bucket_key_known: None,
            waiting: VecDeque::new(),
            leases: BTreeMap::new(),
            peer_rounds: BTreeMap::new(),
            unanswered: BTreeMap::new(),
            help_task: None,
            help_cancel: Arc::new(AtomicBool::new(false)),
            help_after: 0,
            auto: auto::AutoHelp::default(),
            scout_task: None,
            scout_after: 0,
            scout_round: 0,
            too_old: BTreeMap::new(),
            poll_task: None,
            poll_after: 0,
            poll_round: 0,
            fetch_task: None,
            offered: VecDeque::new(),
            declined: BTreeMap::new(),
            served: None,
            chores: JoinSet::new(),
            chore_gate: Arc::new(tokio::sync::Semaphore::new(delivery::FAN_OUT)),
            hardware_task: None,
            trial_task: None,
            trial_seed: 0,
            outlet_tasks: JoinSet::new(),
            knowledge: Arc::new(std::sync::OnceLock::new()),
            knowledge_task: None,
            tune: tune::Tuner::new(tuner),
        }
    }

    async fn publish(&mut self) {
        self.published_ms = self.now_ms();
        self.unpublished = false;
        let _ = self
            .events
            .send(Event::Training(TrainingEvent::new(self.state.clone())))
            .await;
    }

    /// Progress of a running run: told to the page a few times a second at most.
    async fn publish_progress(&mut self) {
        if self.now_ms().saturating_sub(self.published_ms) >= PUBLISH_EVERY_MS {
            self.publish().await;
        } else {
            self.unpublished = true;
        }
    }

    async fn run(
        &mut self,
        commands: Receiver<Option<TrainingCommand>>,
        peers: Receiver<grid::PeerWork>,
    ) {
        let configured = self.config.is_some();
        self.open().await;
        if configured {
            self.publish().await;
        }
        let mut looked = tokio::time::Instant::now();
        loop {
            // Worked out anew each time round: whatever ended the last wait may have
            // given the actor something to do, or taken the last of it away.
            let next_look = looked + if self.resting() { RESTING_TICK } else { TICK };
            tokio::select! {
                biased;
                command = commands.recv() => {
                    match command {
                        Ok(Some(command)) => {
                            self.command(command).await;
                            self.publish().await;
                        }
                        Ok(None) | Err(_) => break,
                    }
                }
                incoming = peers.recv() => {
                    if let Ok(incoming) = incoming { self.receive_peer(incoming).await; }
                }
                result = joined(&mut self.slice) => self.finish_slice(result).await,
                result = joined(&mut self.help_task) => {
                    self.finish_help(result);
                    // The next packet is asked for at once, not on the next tick.
                    if !crate::model_priority::busy() {
                        self.tick_help().await;
                    }
                    self.publish().await;
                }
                result = joined(&mut self.scout_task) => {
                    if self.finish_scout(result).await {
                        self.publish().await;
                    }
                }
                result = joined(&mut self.poll_task) => {
                    if self.finish_poll(result).await {
                        self.publish().await;
                    }
                }
                result = joined(&mut self.fetch_task) => {
                    self.finish_fetch(result).await;
                    self.publish().await;
                }
                Some(_) = self.chores.join_next() => {}
                Some(sent) = self.outlet_tasks.join_next() => {
                    if let Ok(sent) = sent {
                        self.finish_sent(sent).await;
                        self.publish().await;
                    }
                }
                result = joined(&mut self.knowledge_task) => {
                    self.finish_knowledge(result);
                    self.publish().await;
                }
                result = joined(&mut self.trial_task) => {
                    self.finish_trial(result);
                    self.publish().await;
                }
                result = joined(&mut self.hardware_task) => {
                    if let Ok(hardware) = result {
                        self.state.hardware = Some(hardware.bounded());
                        self.publish().await;
                    }
                }
                event = self.tune.next_event() => self.tune_event(event).await,
                () = tokio::time::sleep_until(next_look) => {
                    self.tick().await;
                    looked = tokio::time::Instant::now();
                }
            }
        }
        self.close().await;
    }

    /// Takes the storage lock, reopens the saved run and reads the library.
    async fn open(&mut self) {
        if let Some(config) = &self.config {
            let root = config.directory.clone();
            if let Ok(Ok(lock)) =
                tokio::task::spawn_blocking(move || storage::acquire_lock(&root)).await
            {
                self.storage_lock = Some(lock);
            } else {
                self.state.error = Some("Training storage is unavailable or open in another Sovra window. Close that window and restart this one.".into());
                self.config = None;
            }
        }
        if self.config.is_none() {
            self.state.phase = TrainingPhase::Unavailable;
            return;
        }
        if let Err(error) = self.load().await {
            // The file is kept. A new run can start; this one is not retried on
            // every visit to the page.
            self.unreadable = true;
            self.fail(error);
        }
        if let Err(error) = self.load_library().await {
            self.state.error.get_or_insert(error);
        }
        // The first page the person sees shows each model's privacy check and
        // where it was sent, and a run that finishes before the page is
        // opened follows the saved switches.
        self.load_outlets().await;
        self.load_tune().await;
    }

    /// Hands every owned task back and saves the run before the app goes away.
    /// No new round is started.
    async fn close(&mut self) {
        self.close_tune().await;
        self.halt.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(slice) = self.slice.take()
            && let Ok(slice) = slice.await
        {
            self.absorb(slice);
        }
        if self.session.is_some()
            && self.dirty
            && let Err(error) = self.save_now().await
        {
            tracing::warn!(%error, "the last training rounds could not be saved on quit");
        }
        self.stop_help();
        // These wait on the network, so they are cut short: a helped computer that has
        // gone would hold up quitting for a minute. A training step that is out still
        // ends, because the runtime waits for its blocking work.
        if let Some(task) = self.help_task.take() {
            task.abort();
            let _ = task.await;
        }
        if let Some(task) = self.scout_task.take() {
            task.abort();
            let _ = task.await;
        }
        if let Some(task) = self.poll_task.take() {
            task.abort();
            let _ = task.await;
        }
        if let Some(task) = self.fetch_task.take() {
            task.abort();
            let _ = task.await;
        }
        self.chores.shutdown().await;
        if let Some(task) = self.trial_task.take() {
            let _ = task.await;
        }
        if let Some(task) = self.hardware_task.take() {
            let _ = task.await;
        }
        // A pool folder being written is swapped in whole or not at all.
        if let Some(task) = self.knowledge_task.take() {
            let _ = task.await;
        }
        self.waiting.clear();
        self.session = None;
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.clock.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn engine(&self) -> Option<Arc<dyn TrainingEngine>> {
        self.config.as_ref().map(|config| config.engine.clone())
    }

    fn root(&self) -> Option<PathBuf> {
        self.config.as_ref().map(|config| config.directory.clone())
    }

    /// Nothing is trained, taught, shared, helped or fetched, so nothing needs a
    /// look several times a second.
    fn resting(&self) -> bool {
        self.session.is_none()
            && self.slice.is_none()
            && self.state.sharing.is_none()
            && !self
                .state
                .helping
                .as_ref()
                .is_some_and(|help| help.phase.active())
            && self.offered.is_empty()
            && self.fetch_task.is_none()
            && !self.tune_working()
            && !self.unpublished
    }

    /// Asks the engine about this computer on a blocking task. One at a time.
    ///
    /// Not at start-up: the engine opens the graphics card and races it against the
    /// processor on a small model, and an open card keeps a driver thread awake for
    /// as long as Sovra runs. Most people who open Sovra never train a model.
    fn probe_hardware(&mut self) {
        if self.hardware_task.is_some() {
            return;
        }
        if let Some(engine) = self.engine() {
            self.hardware_task = Some(tokio::task::spawn_blocking(move || engine.hardware()));
        }
    }

    /// What this computer has, looked up now when the Training page has not been
    /// opened since Sovra started.
    async fn known_hardware(&mut self) -> HardwareInfo {
        if self.state.hardware.is_none() {
            self.probe_hardware();
            if let Ok(hardware) = joined(&mut self.hardware_task).await {
                self.state.hardware = Some(hardware.bounded());
            }
        }
        self.state.hardware.clone().unwrap_or_default()
    }

    async fn tick(&mut self) {
        if self.groups.changed() {
            let before = (self.state.groups.clone(), self.state.group_missing);
            self.refresh_groups().await;
            self.unpublished |=
                (&self.state.groups, self.state.group_missing) != (&before.0, before.1);
        }
        self.sync_sharing().await;
        if self.session.is_some() {
            self.sweep_helpers().await;
        }
        let idle = !crate::model_priority::busy();
        if self.state.phase == TrainingPhase::Running && self.slice.is_none() {
            if idle {
                // Interactive work comes first. This is app activity, not OS idle
                // detection.
                self.spawn_slice();
            } else if self.dirty
                && self.now_ms().saturating_sub(self.saved_ms) >= self.save_every_ms
                && let Err(error) = self.save_now().await
            {
                self.fail(error);
                self.publish().await;
            }
        }
        let mut changed = self.tick_auto(idle).await;
        if idle && self.tick_help().await {
            changed = true;
        }
        if self.tick_delivery().await {
            changed = true;
        }
        self.tick_tune();
        if changed {
            self.publish().await;
        }
        if self.unpublished && self.now_ms().saturating_sub(self.published_ms) >= PUBLISH_EVERY_MS {
            self.publish().await;
        }
    }

    /// The run itself broke. The in-memory copy is dropped and the last saved
    /// step stays on disk; Resume reopens it.
    fn fail(&mut self, error: String) {
        self.session = None;
        self.wanted = Wanted::Continue;
        self.dirty = false;
        self.state.phase = if self.filename.is_none() {
            TrainingPhase::Ready
        } else if self.ending.stopped || self.state.progress.is_complete() {
            TrainingPhase::Complete
        } else {
            TrainingPhase::Paused
        };
        self.state.error = Some(error);
        self.drop_sharing();
        // Dropping a waiting request answers it "unavailable".
        self.waiting.clear();
    }

    async fn command(&mut self, command: TrainingCommand) {
        if self.config.is_none() {
            return;
        }
        if !matches!(command, TrainingCommand::Load) {
            self.state.error = None;
            self.state.notice = None;
        }
        // A refused command changes nothing but the message.
        if let Err(error) = self.handle(command).await {
            self.state.error = Some(error);
        }
    }

    async fn handle(&mut self, command: TrainingCommand) -> Result<(), String> {
        if let TrainingCommand::Tune(command) = command {
            // Teaching real models shows its own messages in its own section.
            let result = match command.validate() {
                Ok(()) => self.tune_command(command).await,
                Err(error) => Err(error.to_string()),
            };
            if let Err(error) = result {
                self.state.tune.error = Some(error);
            }
            return Ok(());
        }
        command.validate().map_err(|error| error.to_string())?;
        match command {
            TrainingCommand::Load => self.reload().await,
            TrainingCommand::Start(plan) => self.start(*plan).await,
            TrainingCommand::Pause => self.pause().await,
            TrainingCommand::Resume => self.resume().await,
            TrainingCommand::Stop => self.stop().await,
            TrainingCommand::StopHelping => {
                self.stop_helping();
                Ok(())
            }
            TrainingCommand::Help { group, device } => self.start_help(group, device).await,
            TrainingCommand::Try { model, prompt } => self.try_model(model, prompt),
            TrainingCommand::Share { model, group } => self.share(model, group).await,
            TrainingCommand::StopSharing => self.stop_sharing().await,
            TrainingCommand::SaveBucket { settings, secret } => {
                self.save_bucket(settings, secret).await
            }
            TrainingCommand::ForgetBucket => self.forget_bucket().await,
            TrainingCommand::SetAutomaticBackup(on) => self.set_automatic_backup(on).await,
            TrainingCommand::SetAutomaticOllama(on) => self.set_automatic_ollama(on).await,
            TrainingCommand::BackUp(model) => self.back_up(model),
            TrainingCommand::AddToOllama(model) => self.add_to_ollama(model),
            TrainingCommand::CheckKnowledge => self.read_knowledge(knowledge::Job::Check),
            TrainingCommand::PrepareForPool => self.read_knowledge(knowledge::Job::Prepare),
            TrainingCommand::Tune(_) => Ok(()),
        }
    }

    /// The page was opened: bring everything it shows up to date.
    async fn reload(&mut self) -> Result<(), String> {
        self.probe_hardware();
        if self.session.is_none()
            && self.slice.is_none()
            && !self.unreadable
            && let Err(error) = self.load().await
        {
            self.unreadable = true;
            self.fail(error);
        }
        // After the saved run is open, because it can be with one of them.
        self.refresh_groups().await;
        self.load_library().await?;
        self.load_outlets().await;
        self.load_tune().await;
        self.export_if_owed().await;
        // Marks may have changed in Knowledge since the page last looked.
        // Before knowledge is attached there is nothing to read yet.
        if self.state.knowledge.is_some() {
            let _ = self.read_knowledge(knowledge::Job::Check);
        }
        // Look for models the group is offering now, on every computer of it.
        self.poll_soon();
        self.sync_deliveries().await;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
