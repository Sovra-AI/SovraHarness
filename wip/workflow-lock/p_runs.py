import sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
R='crates/sovra-runtime/src/workflow_runs.rs'
s=open(R).read()
# the hand-over moved to its own file
a=s.index('/// The giving end of [`workflow_store_handoff`].')
b=s.index('/// What carries a workflow\'s actions out.')
s=s[:a]+s[b:]
open(R,'w').write(s)
sub(R,[
('''//! - **One loop, and nothing slow in it.**''','''//! - **It waits outside while the door is shut.** While Sovra is locked, while
//!   nobody is signed in, and while the saved data is being moved, there is no
//!   service and no driver: nothing starts, goes on, comes due, is answered or
//!   is read, and whoever asks is told why in a sentence. When the door shuts,
//!   a step that is going has a moment to end and be written down, and is cut
//!   off after it, as when Sovra closes. When the door opens, the service
//!   starts again as Sovra does: runs go on from what they wrote down, and a
//!   set time that has passed is dealt with as one that was missed.
//! - **One loop, and nothing slow in it.**'''),
('''/// How long the driver waits at the start for the connected apps''','''/// When the door shuts: how long the commands that are being carried out have
/// to end, and after them how long a step that is going has.
const COMMANDS_END: Duration = Duration::from_secs(1);
const STEPS_END: Duration = Duration::from_secs(2);
/// How long the driver waits at the start for the connected apps'''),
('''/// What the service is started with, once the runtime has built the runner.
pub(crate) struct BringUp {''','''/// What the service is started with, once the runtime has built the runner.
/// It is started with the same again each time the door opens.
#[derive(Clone)]
pub(crate) struct BringUp {'''),
('''        talk: WorkflowTalk,
        actions: LiveActions,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let FromTheDesk {
            reader: desk,
            run_door,
            turned_off,
        } = desk;
        let (messages, inbox) = async_channel::bounded(QUEUE);
        let definitions = Arc::new(DeskDefinitions::new(desk.clone()));
        let (ready, started) = oneshot::channel();
        let settings = services
            .as_ref()
            .map_or_else(DriverSettings::default, |services| services.settings);
        let given = services.as_ref();
        let parts = Parts {
            desk,
            run_door,
            talk,
            definitions,
            events: events.clone(),
            catalogue: actions,
            clock: given
                .and_then(|services| services.clock.clone())
                .unwrap_or_else(|| WorkflowClock::system(crate::local_zone)),
            one_try_at_a_time: Arc::default(),
            times: SavedTimes::new(given.and_then(|services| services.records.clone())),
        };
        let driver = match services {
            Some(services) => {
                handle.spawn(bring_up(services, parts.clone(), ready));
                Driver::Starting
            }
            None => Driver::Absent(NOT_SET_UP),
        };
        let service = Service {
            driver,
            parts,
            watched: Watched::default(),
            on_their_way: OnTheirWay::default(),
            listed: None,
            marked: Marked::default(),
            told_questions: None,
            told_standing: None,
            told_latest: BTreeMap::new(),
            told_from: None,
            followed: Followed::default(),
            turned_off_early: BTreeMap::new(),
            store: None,
            settings,
            asking: BTreeMap::new(),
            in_chats: InChats::default(),
            untold: BTreeMap::new(),
            look_at: BTreeSet::new(),
            looking: JoinSet::new(),
            jobs: JoinSet::new(),
            starting_by_the_clock: JoinSet::new(),
            set_times: watch::channel(BTreeMap::new()).1,
            messages: messages.clone(),
            notices: None,
        };
        let task = handle.spawn(service.run(inbox, turned_off, started));
        Self {
''','''        talk: WorkflowTalk,
        actions: LiveActions,
        door: WorkflowDoor,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (messages, inbox) = async_channel::bounded(QUEUE);
        let AtTheDoor { .. } = AtTheDoor::default();
        let keeper = Keeper {
            services,
            desk,
            talk,
            actions,
            door,
            events: events.clone(),
            messages: messages.clone(),
        };
        let task = handle.spawn(keeper.keep(inbox));
        Self {
'''),
('''/// Starts the driver once its store is there. A store''','''/// What outlives the service when the door shuts. It is a few numbers and
/// nothing of what any workflow or run says.
#[derive(Default)]
struct AtTheDoor {
    /// What a screen asked to be shown before the door had opened, shown once
    /// it has.
    watched: Watched,
    listed: Option<WorkflowId>,
    /// The runs that lines in chats are about.
    followed: Followed,
    /// Workflows turned off with no driver to stop their runs.
    turned_off: BTreeMap<WorkflowId, TurnedOff>,
    /// Tries whose end the desk has not been told of.
    untold: BTreeMap<RunId, WorkflowId>,
}

/// Has the service there while the door is open, and speaks for it while it
/// is not.
struct Keeper {
    services: Option<BringUp>,
    desk: FromTheDesk,
    talk: WorkflowTalk,
    actions: LiveActions,
    door: WorkflowDoor,
    events: Sender<Event>,
    messages: Sender<Message>,
}

impl Keeper {
    /// Until Sovra closes.
    async fn keep(self, inbox: Receiver<Message>) {
        let mut waiting = AtTheDoor::default();
        while let Some(inside) = self.go_in(&inbox, &mut waiting).await {
            let service = self.service(waiting);
            let shut = service
                .run(&inbox, &self.desk.turned_off, &self.door)
                .await;
            // Everything it had open is let go of by now.
            drop(inside);
            let Some(left) = shut else { return };
            waiting = left;
            tracing::info!(why = ?self.door.why_shut(), "workflows wait");
        }
    }

    /// Waits until the door is open, and answers whoever asks meanwhile.
    /// `None` when Sovra closes.
    async fn go_in(&self, inbox: &Receiver<Message>, waiting: &mut AtTheDoor) -> Option<Inside> {
        let mut desk_open = true;
        loop {
            tokio::select! {
                // In first, so that nobody is turned away from an open door.
                biased;
                inside = self.door.enter() => return Some(inside),
                turned_off = self.desk.turned_off.recv(), if desk_open => match turned_off {
                    Ok((id, how)) => {
                        waiting.turned_off.insert(id, how);
                    }
                    Err(_) => desk_open = false,
                },
                message = inbox.recv() => match message {
                    Ok(message) => self.turn_away(message, waiting).await,
                    Err(_) => return None,
                },
            }
        }
    }

    /// Why nothing can be done now, in the words a person is told.
    fn why(&self) -> &'static str {
        let why = self.door.why_shut().unwrap_or(WhyWaiting::StartingUp);
        match &self.services {
            None => NOT_SET_UP,
            // Without the database nobody will find out who is signed in.
            Some(services) if why == WhyWaiting::StartingUp && services.store.has_none() => NO_STORE,
            Some(_) => why.words(),
        }
    }

    async fn turn_away(&self, message: Message, waiting: &mut AtTheDoor) {
        let why = self.why();
        let starting = why == STARTING_UP;
        match message {
            Message::Command { command, reply } => {
                // Sovra has just opened: the window asks for what it shows
                // before the saved sign-in has been read.
                if starting {
                    remember(&command, &mut waiting.watched, &mut waiting.listed);
                }
                let refusal = WorkflowEvent::Refused(command.refused(WhyNot::NotNow, why));
                if let Some(reply) = reply {
                    let _ = reply.send(refusal.clone());
                }
                let _ = self.events.send(Event::Workflow(refusal)).await;
            }
            Message::Read(read) => read.refuse(if starting {
                RunsNotRead::Starting
            } else {
                RunsNotRead::Unavailable(why)
            }),
            Message::Follow { runs } => {
                waiting.followed.add(runs);
            }
            // Whoever minds the set times has ended with the service, and
            // plans again when the next one does.
            Message::Due { .. } | Message::NotStarted { .. } => {}
        }
    }

    /// A service that begins as Sovra does: with nothing read, and its driver
    /// still to come up.
    fn service(&self, waiting: AtTheDoor) -> Service {
        let given = self.services.as_ref();
        let parts = Parts {
            desk: self.desk.reader.clone(),
            run_door: self.desk.run_door.clone(),
            talk: self.talk.clone(),
            definitions: Arc::new(DeskDefinitions::new(self.desk.reader.clone())),
            events: self.events.clone(),
            catalogue: self.actions.clone(),
            clock: given
                .and_then(|services| services.clock.clone())
                .unwrap_or_else(|| WorkflowClock::system(crate::local_zone)),
            one_try_at_a_time: Arc::default(),
            times: SavedTimes::new(given.and_then(|services| services.records.clone())),
        };
        let mut coming_up = JoinSet::new();
        let driver = match given {
            Some(services) => {
                coming_up.spawn(bring_up(services.clone(), parts.clone()));
                Driver::Starting
            }
            None => Driver::Absent(NOT_SET_UP),
        };
        Service {
            driver,
            coming_up,
            parts,
            watched: waiting.watched,
            on_their_way: OnTheirWay::default(),
            listed: waiting.listed,
            marked: Marked::default(),
            told_questions: None,
            told_standing: None,
            told_latest: BTreeMap::new(),
            told_from: None,
            followed: waiting.followed,
            turned_off_early: waiting.turned_off,
            store: None,
            settings: given.map_or_else(DriverSettings::default, |services| services.settings),
            asking: BTreeMap::new(),
            in_chats: InChats::default(),
            // One may have ended with nobody left to hear of it.
            look_at: waiting.untold.keys().cloned().collect(),
            untold: waiting.untold,
            looking: JoinSet::new(),
            jobs: JoinSet::new(),
            starting_by_the_clock: JoinSet::new(),
            set_times: watch::channel(BTreeMap::new()).1,
            messages: self.messages.clone(),
            notices: None,
        }
    }
}

/// What a screen asked to be shown is remembered, and shown once the driver
/// is up without being asked for again. A change is not remembered: a person
/// presses again.
fn remember(command: &WorkflowCommand, watched: &mut Watched, listed: &mut Option<WorkflowId>) {
    match command {
        WorkflowCommand::OpenRun { run } => watched.open(run.clone()),
        WorkflowCommand::ListRuns { workflow } => *listed = Some(workflow.clone()),
        WorkflowCommand::RunNow { .. }
        | WorkflowCommand::TryNow { .. }
        | WorkflowCommand::StopRun { .. }
        | WorkflowCommand::StopWorkflow { .. }
        | WorkflowCommand::StopEverything { .. }
        | WorkflowCommand::ResumeEverything { .. }
        | WorkflowCommand::Answer { .. }
        | WorkflowCommand::FinishWaitNow { .. }
        | WorkflowCommand::MoreRuns { .. }
        | WorkflowCommand::ListQuestions => {}
    }
}

/// Starts the driver once its store is there. A store'''),
('''async fn bring_up(
    services: BringUp,
    parts: Parts,
    ready: oneshot::Sender<Result<Up, &'static str>>,
) {
''','''async fn bring_up(services: BringUp, parts: Parts) -> Result<Up, &'static str> {
'''),
('''        let _ = ready.send(Err(NO_STORE));
        return;
''','''        return Err(NO_STORE);
'''),
('''                let _ = ready.send(Ok(Up {
                    driver,
                    store,
                    left,
                    stopped,
                }));
                return;
''','''                return Ok(Up {
                    driver,
                    store,
                    left,
                    stopped,
                });
'''),
('''struct Service {
    driver: Driver,
''','''struct Service {
    driver: Driver,
    /// The one task that starts the driver, until it has.
    coming_up: JoinSet<Result<Up, &'static str>>,
'''),
('''    async fn run(
        mut self,
        inbox: Receiver<Message>,
        turned_off: Receiver<(WorkflowId, TurnedOff)>,
        mut started: oneshot::Receiver<Result<Up, &'static str>>,
    ) {
''','''    /// Until the door shuts, and then what is still to be done once it is open
    /// again; or until Sovra closes, and then `None`. Either way nothing that
    /// is saved is open any more afterwards.
    async fn run(
        mut self,
        inbox: &Receiver<Message>,
        turned_off: &Receiver<(WorkflowId, TurnedOff)>,
        door: &WorkflowDoor,
    ) -> Option<AtTheDoor> {
'''),
('''        let mut desk_open = true;
        loop {
            tokio::select! {
                message = inbox.recv() => match message {
''','''        let mut desk_open = true;
        let shut = loop {
            tokio::select! {
                () = door.shut() => break true,
                message = inbox.recv() => match message {
'''),
('''                    Err(_) => break,
                },
                id = turned_off.recv()''','''                    Err(_) => break false,
                },
                id = turned_off.recv()'''),
('''                driver = &mut started, if matches!(self.driver, Driver::Starting) => {
                    self.notices = self.came_up(driver.unwrap_or(Err(SHUT_DOWN)));
                }
''','''                Some(driver) = self.coming_up.join_next(), if !self.coming_up.is_empty() => {
                    self.notices = self.came_up(driver.unwrap_or(Err(SHUT_DOWN)));
                }
'''),
('''                tell_at = Some(tell_at.map_or(due, |at| at.min(due)));
            }
        }
        self.starting_by_the_clock.shutdown().await;
        self.looking.shutdown().await;
        self.in_chats.finish().await;
        self.jobs.shutdown().await;
        if let Driver::Ready(driver) = &self.driver {
            driver.shutdown().await;
        }
    }
''','''                tell_at = Some(tell_at.map_or(due, |at| at.min(due)));
            }
        };
        self.end(shut).await;
        shut.then(|| AtTheDoor {
            // The window forgets what it showed, and asks for it again.
            watched: Watched::default(),
            listed: None,
            followed: self.followed.untold(),
            turned_off: std::mem::take(&mut self.turned_off_early),
            untold: std::mem::take(&mut self.untold),
        })
    }

    /// Ends everything this service has going. With `hear_out`, what a person
    /// asked for a moment ago and a step that is going get to end by
    /// themselves, for a short while.
    async fn end(&mut self, hear_out: bool) {
        self.starting_by_the_clock.shutdown().await;
        self.looking.shutdown().await;
        // A driver that came up just now is one to be shut down as well.
        self.coming_up.abort_all();
        while let Some(came) = self.coming_up.join_next().await {
            if let Ok(Ok(up)) = came {
                up.driver.shutdown().await;
            }
        }
        if hear_out {
            let _ = tokio::time::timeout(COMMANDS_END, async {
                while self.jobs.join_next().await.is_some() {}
            })
            .await;
            if let Driver::Ready(driver) = &self.driver {
                driver.close(STEPS_END).await;
            }
        }
        self.in_chats.finish().await;
        self.jobs.shutdown().await;
        if let Driver::Ready(driver) = &self.driver {
            driver.shutdown().await;
        }
    }
'''),
('''                // What a screen asked to be shown is remembered, and shown
                // once the driver is up without being asked for again. A
                // change is not remembered: a person presses again.
                match &command {
                    WorkflowCommand::OpenRun { run } => self.watched.open(run.clone()),
                    WorkflowCommand::ListRuns { workflow } => {
                        self.listed = Some(workflow.clone());
                    }
                    WorkflowCommand::RunNow { .. }
                    | WorkflowCommand::TryNow { .. }
                    | WorkflowCommand::StopRun { .. }
                    | WorkflowCommand::StopWorkflow { .. }
                    | WorkflowCommand::StopEverything { .. }
                    | WorkflowCommand::ResumeEverything { .. }
                    | WorkflowCommand::Answer { .. }
                    | WorkflowCommand::FinishWaitNow { .. }
                    | WorkflowCommand::MoreRuns { .. }
                    | WorkflowCommand::ListQuestions => {}
                }
''','''                remember(&command, &mut self.watched, &mut self.listed);
'''),
('''    WorkflowRuns as ListedRuns, may_try_now''','''    WhyWaiting, WorkflowRuns as ListedRuns, may_try_now'''),
('''use crate::workflow_talk::WorkflowTalk;
''','''use crate::workflow_door::{Inside, WorkflowDoor};
use crate::workflow_store::WorkflowStoreTaker;
use crate::workflow_talk::WorkflowTalk;
'''),
])
s=open(R).read()
s=s.replace("        let AtTheDoor { .. } = AtTheDoor::default();\n","")
open(R,'w').write(s)
D='crates/sovra-runtime/src/workflows/driver.rs'
sub(D,[
('''    Shutdown {
        reply: oneshot::Sender<()>,
    },
}
''','''    /// Nothing new is begun; what is going has this long to end.
    Close {
        hear_out: Duration,
        reply: oneshot::Sender<()>,
    },
    Shutdown {
        reply: oneshot::Sender<()>,
    },
}
'''),
('''            copies: TrialCopies::default(),
            ports,
''','''            copies: TrialCopies::default(),
            closing: AtomicBool::new(false),
            ports,
'''),
('''    /// Stops the driver and waits until its tasks have gone. Nothing is
    /// written''','''    /// Stops the driver as [`Self::shutdown`] does, but begins no further step
    /// and gives one that is going `hear_out` to end and be written down
    /// first: a step whose end is written is never asked about later.
    pub async fn close(&self, hear_out: Duration) {
        let _ = self
            .ask(|reply| Request::Close { hear_out, reply })
            .await;
    }

    /// Stops the driver and waits until its tasks have gone. Nothing is
    /// written'''),
('''            Request::Shutdown { reply } => {
                self.tasks.shutdown().await;
''','''            Request::Close { hear_out, reply } => {
                self.shared.closing.store(true, Ordering::SeqCst);
                let _ = tokio::time::timeout(hear_out, async {
                    while self.tasks.join_next().await.is_some() {}
                })
                .await;
                self.tasks.shutdown().await;
                let _ = reply.send(());
                return true;
            }
            Request::Shutdown { reply } => {
                self.tasks.shutdown().await;
'''),
])
sub('crates/sovra-runtime/src/workflows/run.rs',[
('''    /// The working copies trial runs are run on.
    pub(super) copies: TrialCopies,
}
''','''    /// The working copies trial runs are run on.
    pub(super) copies: TrialCopies,
    /// The driver is about to stop: nothing further is begun, and a run goes
    /// on under the next driver from what it wrote down.
    pub(super) closing: AtomicBool,
}
'''),
('''        loop {
            self.take_mail().await?;
            if !self.state.is_in_progress() {
                return Ok(RunEnd::Ended);
            }
''','''        loop {
            self.take_mail().await?;
            if !self.state.is_in_progress() {
                return Ok(RunEnd::Ended);
            }
            if self.shared.closing.load(Ordering::SeqCst) {
                return Ok(RunEnd::Waiting);
            }
'''),
('''                if self.mail.has_any() {
                    break;
                }
                self.perform(effect).await?;
''','''                if self.mail.has_any() || self.shared.closing.load(Ordering::SeqCst) {
                    break;
                }
                self.perform(effect).await?;
'''),
])
L='crates/sovra-runtime/src/lib.rs'
sub(L,[
('''pub use workflow_runs::{
    WorkflowActions, WorkflowServices, WorkflowStoreGiver, WorkflowStoreTaker,
    workflow_store_handoff,
};
''','''pub use workflow_runs::{WorkflowActions, WorkflowServices};
pub use workflow_store::{WorkflowStoreGiver, WorkflowStoreTaker, workflow_store_handoff};
'''),
('''mod workflow_desk;
mod workflow_runs;
mod workflow_talk;
''','''mod workflow_desk;
mod workflow_door;
mod workflow_runs;
mod workflow_store;
mod workflow_talk;
'''),
('''    let access_gate = vault::WorkspaceAccessGate::new();
''','''    // Workflows are let go on only while Sovra is unlocked and somebody is signed in.
    let workflow_door = workflow_door::WorkflowDoor::new(
        workflow_services
            .as_ref()
            .map(|services| services.store.place()),
    );
    let access_gate = vault::WorkspaceAccessGate::new(workflow_door.clone());
'''),
('''        workflow_files,
        mcp.workflow_actions(),
        workflow_desk::DeskTells {''','''        workflow_files,
        mcp.workflow_actions(),
        workflow_door.clone(),
        workflow_desk::DeskTells {'''),
('''        workflow_talk,
        mcp.workflow_actions(),
        events.clone(),
        &handle,
    );
    if memory''','''        workflow_talk,
        mcp.workflow_actions(),
        workflow_door,
        events.clone(),
        &handle,
    );
    if memory'''),
('''        let chat_reload = chat_history.loader();
''','''        let chat_reload = chat_history.loader();
        let apps_unlocked = mcp.unlocked();
'''),
('''                    control_unlock.invalidate_recall();
                    auth_reload();
''','''                    control_unlock.invalidate_recall();
                    apps_unlocked();
                    auth_reload();
'''),
])

sub('crates/sovra-runtime/src/workflow_runs/followed.rs',[
('''    /// The runs `marked` is about.
''','''    /// The same runs, with nothing told of any yet: the screens forgot what
    /// they were told.
    pub(super) fn untold(&self) -> Self {
        Self(self.0.keys().map(|run| (run.clone(), None)).collect())
    }

    /// The runs `marked` is about.
'''),
])
sub('crates/sovra-runtime/src/workflows/driver.rs',[('''use std::sync::Arc;
''','''use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
''')])
sub('crates/sovra-runtime/src/workflows/run.rs',[('''use std::sync::Arc;
''','''use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
''')])
C='crates/sovra-core/src/workflow_runs.rs'
s=open(C).read()
i=s.index('pub const STARTING_UP')
j=s.index(';\n',i)+2
s=s[:j]+open('/home/shaun/.cache/wf-main/why.rs').read()+s[j:]
open(C,'w').write(s)
