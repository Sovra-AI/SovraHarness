//! The reader against a desk and a service with nothing behind them but
//! memory: the answer goes to whoever asked, the screens hear what they
//! always hear, and nothing the window watches is moved.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_channel::Receiver;
use async_trait::async_trait;
use sovra_core::workflow_desk::{DeskCommand, DeskEvent, PersonAt, Proposer, WorkflowView};
use sovra_core::workflow_runs::StartAnswer;
use sovra_core::workflows::{
    ActedFrom, ActionCall, ActionName, ActionOutcome, ActionRunner, Answer, AskKind, AskStep,
    Definition, DueTimer, Edit, EndedRun, Forget, Forgotten, JournalEntry, JournalHead, OnExpiry,
    OpenWait, RunEvent, RunIndex, RunListing, SequenceRef, Slot, StartClaim, StartTime, StartedBy,
    Step, StepId, StoredJournal, Template, TriggerEventId, TurnWent, Value, When, Who,
    WhyNotStarted, WorkflowError, WorkflowStore, builtin_actions,
};
use sovra_core::{Event, Timestamp};

use super::*;
use crate::artifacts::ArtifactRuntime;
use crate::chat_history::ChatHistoryRuntime;
use crate::workflow_desk::WorkflowDesk;
use crate::workflow_door::WorkflowDoor;
use crate::workflow_runs::set_times::{DueStart, DueWent};
use crate::workflow_runs::{BringUp, FromTheDesk, GATHER, WorkflowRuns, WorkflowStoreTaker};
use crate::workflow_store::{WorkflowStoreGiver, workflow_store_handoff};
use crate::workflow_talk::WorkflowTalk;
use crate::workflows::DriverSettings;

mod rows;
mod stopping;
mod watching;

// ---------------------------------------------------------------------------
// A store, a runner and a Sovra to ask
// ---------------------------------------------------------------------------

struct Kept {
    workflow: WorkflowId,
    entries: Vec<JournalEntry>,
    head: JournalHead,
    index: RunIndex,
}

/// What the store cannot do, until the test says that it can again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Down {
    /// No run can be read.
    Runs,
    /// Nobody can be told which questions are open.
    Questions,
    /// Which runs are going can be told to whoever has just asked for the
    /// newest runs, as the rows do, and to nobody else.
    Overall,
}

/// Holds back whoever comes, for as long as the test keeps it shut.
#[derive(Default)]
struct Gate(tokio::sync::watch::Sender<bool>);

impl Gate {
    fn shut(&self) {
        self.0.send_replace(true);
    }

    fn open(&self) {
        self.0.send_replace(false);
    }

    async fn pass(&self) {
        let _ = self.0.subscribe().wait_for(|shut| !shut).await;
    }

    /// Returns once somebody is held back.
    async fn holds_somebody(&self) {
        while self.0.receiver_count() == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
}

#[derive(Default)]
struct Rows {
    down: BTreeSet<Down>,
    /// How often somebody asked for what the store could not give.
    asked_in_vain: usize,
    /// The newest runs were asked for a moment ago.
    just_listed: bool,
    owners: u64,
    runs: BTreeMap<RunId, Kept>,
    used: BTreeMap<(WorkflowId, TriggerEventId), RunId>,
}

/// Keeps runs in memory, as the port asks.
#[derive(Default)]
struct InMemory {
    rows: Mutex<Rows>,
    /// While it is shut the end of a run waits here. That end is then
    /// written, the store says that it was not, and no run can be read.
    ends: Gate,
    /// While it is shut no run is started: whoever starts one waits here.
    starts: Gate,
    /// While it is shut no question is asked: the run waits here with it.
    asks: Gate,
    /// While it is shut no run is read: whoever reads one waits here.
    reads: Gate,
    /// What becomes of reading runs as soon as a run waits for its time.
    once_it_waits: Mutex<Option<Unread>>,
}

/// How a run that is there is not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unread {
    /// The store says that it cannot.
    Refused,
    /// The store says nothing.
    Unanswered,
}

impl InMemory {
    fn rows(&self) -> MutexGuard<'_, Rows> {
        self.rows.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn goes_down(&self, what: Down) {
        self.rows().down.insert(what);
    }

    fn works_again(&self) {
        self.rows().down.clear();
    }

    /// Fails while `what` is down.
    fn give(&self, what: Down) -> Result<(), WorkflowError> {
        let mut rows = self.rows();
        if rows.down.contains(&what) {
            rows.asked_in_vain += 1;
            return Err(WorkflowError::Backend("the test broke it".to_owned()));
        }
        Ok(())
    }

    fn listed(&self, workflow: &WorkflowId) -> Vec<RunListing> {
        self.rows()
            .runs
            .iter()
            .filter(|(_, kept)| kept.workflow == *workflow)
            .filter_map(|(run, kept)| RunListing::of(run, &kept.index))
            .collect()
    }
}

#[async_trait]
impl WorkflowStore for InMemory {
    async fn next_owner(&self) -> Result<u64, WorkflowError> {
        let mut rows = self.rows();
        rows.owners += 1;
        Ok(rows.owners)
    }

    async fn start_run(
        &self,
        workflow: &WorkflowId,
        trigger: &TriggerEventId,
        run: &RunId,
        first: JournalEntry,
        index: RunIndex,
    ) -> Result<StartClaim, WorkflowError> {
        self.starts.pass().await;
        let mut rows = self.rows();
        let claim = (workflow.clone(), trigger.clone());
        if let Some(run) = rows.used.get(&claim) {
            return Ok(StartClaim::AlreadyUsed { run: run.clone() });
        }
        rows.used.insert(claim, run.clone());
        let head = JournalHead {
            count: 1,
            last: Some(first.hash()),
        };
        let kept = Kept {
            workflow: workflow.clone(),
            entries: vec![first],
            head,
            index,
        };
        rows.runs.insert(run.clone(), kept);
        Ok(StartClaim::Started)
    }

    async fn append(
        &self,
        run: &RunId,
        entry: JournalEntry,
        index: RunIndex,
    ) -> Result<(), WorkflowError> {
        if matches!(entry.event, RunEvent::WaitOpened(_)) {
            self.asks.pass().await;
        }
        let loses_it = *self.ends.0.borrow() && matches!(entry.event, RunEvent::Finished { .. });
        if loses_it {
            self.ends.pass().await;
            self.goes_down(Down::Runs);
        }
        let mut rows = self.rows();
        let kept = rows
            .runs
            .get_mut(run)
            .ok_or_else(|| WorkflowError::NotFound(run.to_string()))?;
        if entry.seq != kept.head.count || entry.prev != kept.head.last {
            return Err(WorkflowError::Conflict {
                expected: entry.seq,
                found: kept.head.count,
            });
        }
        kept.head = JournalHead {
            count: kept.head.count + 1,
            last: Some(entry.hash()),
        };
        let waits = matches!(entry.event, RunEvent::TimerSet(_));
        kept.entries.push(entry);
        kept.index = index;
        drop(rows);
        if waits {
            let from_now_on = self
                .once_it_waits
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            match from_now_on {
                Some(Unread::Refused) => self.goes_down(Down::Runs),
                Some(Unread::Unanswered) => self.reads.shut(),
                None => {}
            }
        }
        if loses_it {
            self.give(Down::Runs)?;
        }
        Ok(())
    }

    async fn load(&self, run: &RunId) -> Result<StoredJournal, WorkflowError> {
        self.reads.pass().await;
        self.give(Down::Runs)?;
        self.rows()
            .runs
            .get(run)
            .map(|kept| StoredJournal {
                entries: kept.entries.clone(),
                head: kept.head,
            })
            .ok_or_else(|| WorkflowError::NotFound(run.to_string()))
    }

    async fn runs_in_progress(&self) -> Result<Vec<(RunId, WorkflowId)>, WorkflowError> {
        let for_the_rows = std::mem::take(&mut self.rows().just_listed);
        if !for_the_rows {
            self.give(Down::Overall)?;
        }
        Ok(self
            .rows()
            .runs
            .iter()
            .filter(|(_, kept)| kept.index.in_progress)
            .map(|(run, kept)| (run.clone(), kept.workflow.clone()))
            .collect())
    }

    async fn runs_started_since(
        &self,
        workflow: &WorkflowId,
        since: Timestamp,
    ) -> Result<u32, WorkflowError> {
        let started = self
            .listed(workflow)
            .into_iter()
            .filter(|run| !run.trial && run.started_at >= since)
            .count();
        Ok(u32::try_from(started).unwrap_or(u32::MAX))
    }

    async fn list_runs(
        &self,
        workflow: &WorkflowId,
        limit: usize,
        before: Option<&RunCursor>,
    ) -> Result<Vec<RunListing>, WorkflowError> {
        self.rows().just_listed = true;
        Ok(RunListing::page(self.listed(workflow), limit, before))
    }

    async fn count_runs(&self, workflow: &WorkflowId) -> Result<u64, WorkflowError> {
        Ok(u64::try_from(self.listed(workflow).len()).unwrap_or(u64::MAX))
    }

    async fn workflows_with_runs(&self) -> Result<Vec<(WorkflowId, u64)>, WorkflowError> {
        let mut counted: BTreeMap<WorkflowId, u64> = BTreeMap::new();
        for kept in self.rows().runs.values() {
            *counted.entry(kept.workflow.clone()).or_default() += 1;
        }
        Ok(counted.into_iter().collect())
    }

    async fn ended_runs(
        &self,
        workflow: &WorkflowId,
        limit: usize,
    ) -> Result<Vec<EndedRun>, WorkflowError> {
        let ended = self
            .rows()
            .runs
            .iter()
            .filter(|(_, kept)| kept.workflow == *workflow && !kept.index.in_progress)
            .map(|(run, kept)| EndedRun {
                run: run.clone(),
                started_at: kept.index.started_at,
            })
            .collect();
        Ok(EndedRun::first(ended, limit))
    }

    async fn forget_run(&self, run: &RunId, which: Forget) -> Result<Forgotten, WorkflowError> {
        let mut rows = self.rows();
        let going = rows
            .runs
            .get(run)
            .is_some_and(|kept| kept.index.in_progress);
        if going && which == Forget::OnlyEnded {
            return Ok(Forgotten::InProgress);
        }
        rows.runs.remove(run);
        Ok(Forgotten::Gone)
    }

    async fn open_waits(&self) -> Result<Vec<OpenWait>, WorkflowError> {
        self.give(Down::Questions)?;
        Ok(self
            .rows()
            .runs
            .iter()
            .flat_map(|(run, kept)| {
                kept.index.waits.iter().map(|wait| OpenWait {
                    run: run.clone(),
                    workflow: kept.workflow.clone(),
                    wait: wait.clone(),
                })
            })
            .collect())
    }

    async fn due_timers(&self, now: Timestamp) -> Result<Vec<DueTimer>, WorkflowError> {
        Ok(self
            .rows()
            .runs
            .iter()
            .flat_map(|(run, kept)| {
                kept.index
                    .timers
                    .iter()
                    .filter(|(_, due_at)| *due_at <= now)
                    .map(|(timer, due_at)| DueTimer {
                        run: run.clone(),
                        timer: timer.clone(),
                        due_at: *due_at,
                    })
            })
            .collect())
    }
}

/// Says of every action that it happened.
struct SaysYes;

#[async_trait]
impl ActionRunner for SaysYes {
    fn actions(&self) -> Vec<ActionName> {
        builtin_actions().names().cloned().collect()
    }

    async fn carry_out(&self, _: &ActionCall) -> ActionOutcome {
        ActionOutcome::Happened {
            result: Value::record([]),
        }
    }
}

struct Sovra {
    desk: WorkflowDesk,
    runs: WorkflowRuns,
    /// What the screens are told, and the way it goes to them.
    events: Receiver<Event>,
    /// While it is shut nobody hears what the desk says to the screens, so
    /// the desk gets no further than saying it.
    desk_is_heard: Arc<Gate>,
    _chats: ChatHistoryRuntime,
    _folder: tempfile::TempDir,
}

fn on_the_phone() -> PersonAt {
    PersonAt::Phone {
        device: "Sam's phone".to_owned(),
    }
}

fn ask(name: &str) -> Step {
    Step::AskMeFirst(AskStep {
        id: StepId::from(name),
        question: Template::plain("Go ahead?"),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 600_000,
        on_expiry: OnExpiry::Refuse,
    })
}

impl Sovra {
    /// With somewhere to keep runs, or, for `None`, a Sovra that was given
    /// nothing to run workflows with.
    fn start(store: Option<WorkflowStoreTaker>) -> Self {
        let handle = tokio::runtime::Handle::current();
        let folder = tempfile::tempdir().unwrap();
        let (sender, events) = async_channel::unbounded();
        let artifacts = ArtifactRuntime::new(None, sender.clone(), folder.path().into(), None);
        let (turned_off, told_off) = async_channel::unbounded();
        let desk_is_heard = Arc::<Gate>::default();
        let (desk_says, said) = async_channel::bounded(1);
        let (gate, screens) = (Arc::clone(&desk_is_heard), sender.clone());
        handle.spawn(async move {
            while let Ok(event) = said.recv().await {
                gate.pass().await;
                let _ = screens.send(event).await;
            }
        });
        let desk = WorkflowDesk::start(
            None,
            artifacts,
            None,
            crate::workflows::LiveActions::fixed(builtin_actions()),
            WorkflowDoor::open(),
            crate::workflow_desk::DeskTells {
                events: desk_says,
                turned_off,
                shortcuts: crate::workflow_desk::ShortcutLink::pair().1,
            },
            &handle,
        );
        let services = store.map(|store| BringUp {
            store,
            runner: Arc::new(SaysYes),
            settings: DriverSettings {
                longest_nap: Duration::from_millis(40),
                retry_nap: Duration::from_millis(20),
                save_pause: Duration::from_millis(2),
                ..DriverSettings::default()
            },
            clock: None,
            records: None,
        });
        // Kept nowhere: what is said in chats is not what these tests are about.
        let chats = ChatHistoryRuntime::start(None, sender.clone(), &handle);
        let runs = WorkflowRuns::start(
            services,
            FromTheDesk {
                reader: desk.reader(),
                run_door: desk.run_door(),
                turned_off: told_off,
            },
            WorkflowTalk::in_own_chats(chats.lines()),
            crate::workflows::LiveActions::fixed(builtin_actions()),
            WorkflowDoor::open(),
            sender,
            &handle,
        );
        Self {
            desk,
            runs,
            events,
            desk_is_heard,
            _chats: chats,
            _folder: folder,
        }
    }

    /// One that has read back what was left, which is nothing.
    async fn ready() -> Self {
        Self::ready_with(Arc::default()).await
    }

    /// The same, with a store the test holds too.
    async fn ready_with(store: Arc<InMemory>) -> Self {
        let sovra = Self::start(Some(WorkflowStoreTaker::ready(store)));
        sovra
            .told(|event| {
                matches!(event, Event::Workflow(WorkflowEvent::Standing(_))).then_some(())
            })
            .await;
        sovra
    }

    /// From now on the desk answers nobody, until [`Self::desk_answers`].
    fn desk_is_late(&self) {
        self.desk_is_heard.shut();
        // One is on its way to the screens, one waits behind it, and the desk
        // stands there with the third.
        for _ in 0..3 {
            self.desk.send(DeskCommand::List);
        }
    }

    fn desk_answers(&self) {
        self.desk_is_heard.open();
    }

    async fn told<T>(&self, pick: impl Fn(&Event) -> Option<T>) -> T {
        loop {
            let event = tokio::time::timeout(Duration::from_secs(10), self.events.recv())
                .await
                .expect("the screens are told in time")
                .expect("Sovra is running");
            if let Some(found) = pick(&event) {
                return found;
            }
        }
    }

    async fn person(&self, command: DeskCommand) -> Box<WorkflowView> {
        self.desk.send(command);
        self.told(|event| match event {
            Event::WorkflowDesk(
                DeskEvent::Created { view, .. }
                | DeskEvent::Changed { view, .. }
                | DeskEvent::TurnedOn { view }
                | DeskEvent::PutToUse { view },
            ) => Some(view.clone()),
            _ => None,
        })
        .await
    }

    /// A workflow that was put to use, starts by hand and asks "Go ahead?".
    async fn asking(&self) -> Box<WorkflowView> {
        self.on_with(ask("ask")).await
    }

    /// The same, started from `when`.
    async fn asking_from(&self, when: When) -> Box<WorkflowView> {
        self.on_from(when, ask("ask")).await
    }

    /// A workflow that was put to use and does `step`.
    async fn on_with(&self, step: Step) -> Box<WorkflowView> {
        self.on_from(When::ByHand, step).await
    }

    async fn on_from(&self, when: When, step: Step) -> Box<WorkflowView> {
        let made = self
            .person(DeskCommand::CreateDraft {
                request_id: 1,
                title: "Morning note".to_owned(),
                description: String::new(),
                by: Proposer::Person,
                chat: None,
            })
            .await;
        let built = self
            .person(DeskCommand::ApplyEdits {
                id: made.id.clone(),
                edits: vec![
                    Edit::SetWhen { when },
                    Edit::AddStep {
                        at: Slot::new(SequenceRef::Top, 0),
                        step,
                    },
                ],
                by: Proposer::Person,
                from: PersonAt::ThisComputer,
            })
            .await;
        self.person(in_use(&built, PersonAt::ThisComputer)).await
    }

    /// Says that the set time `due_at` has come, for the turning on at
    /// `since`.
    async fn due(&self, workflow: &WorkflowId, since: Timestamp, due_at: Timestamp) -> DueWent {
        let (reply, answer) = oneshot::channel();
        let due = DueStart {
            workflow: workflow.clone(),
            since,
            due_at,
            held: None,
        };
        let sent = self.runs.messages.send(Message::Due { due, reply }).await;
        assert!(sent.is_ok(), "the service is running");
        answer.await.expect("the service answers")
    }

    /// Everything the screens have been told and nobody has read yet.
    fn told_so_far(&self) -> Vec<WorkflowEvent> {
        std::iter::from_fn(|| self.events.try_recv().ok())
            .filter_map(|event| match event {
                Event::Workflow(event) => Some(event),
                _ => None,
            })
            .collect()
    }
}

/// What has the workflow run from here on: its switch when it starts by
/// itself, and otherwise what a press of **Run** does first.
fn in_use(view: &WorkflowView, by: PersonAt) -> DeskCommand {
    let (id, seen, agreed) = (view.id.clone(), view.hash, true);
    if view.starts_by_itself {
        DeskCommand::TurnOn {
            id,
            seen,
            by,
            agreed,
        }
    } else {
        DeskCommand::PutToUse {
            id,
            seen,
            agreed,
            chat: None,
            by,
        }
    }
}

fn press(view: &WorkflowView, press: &str) -> WorkflowCommand {
    WorkflowCommand::RunNow {
        workflow: view.id.clone(),
        seen: view.hash,
        press: press.to_owned(),
        by: on_the_phone(),
        scheduled_too: true,
        agreed: false,
        chat: None,
    }
}

async fn started(reader: &RunsReader, view: &WorkflowView, name: &str) -> RunId {
    match reader.carry_out(press(view, name)).await {
        WorkflowEvent::StartAnswered {
            answer: StartAnswer::Started { run },
            ..
        } => run,
        other => panic!("the run starts: {other:?}"),
    }
}

/// The one open question, once there is one.
async fn question(reader: &RunsReader) -> QuestionRow {
    for _ in 0..500 {
        let open = reader.questions().await.expect("questions can be read");
        if let [only] = open.questions.as_slice() {
            return only.clone();
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the run never asked");
}

// ---------------------------------------------------------------------------
// What a reader is promised
// ---------------------------------------------------------------------------

#[tokio::test]
async fn whoever_asks_gets_the_answer_the_screens_get_and_moves_nothing_they_watch() {
    let sovra = Sovra::ready().await;
    let view = sovra.asking().await;
    let reader = sovra.runs.reader();
    let phone = ActedFrom::phone("Sam's phone");

    let run = started(&reader, &view, "press-1").await;
    // The screens hear of the press as of one from the window.
    sovra
        .told(|event| {
            matches!(
                event,
                Event::Workflow(WorkflowEvent::StartAnswered { press, .. }) if press == "press-1"
            )
            .then_some(())
        })
        .await;
    let asked = question(&reader).await;
    assert_eq!(asked.run, run);
    assert_eq!(asked.who, [Who::Me]);

    // The run comes with the workflow it was made from, each time.
    for _ in 0..2 {
        let opened = reader.run(&run).await.unwrap();
        assert_eq!(opened.run.run, run);
        assert_eq!(
            opened.run.started_by,
            Some(StartedBy::ByHand {
                by: Who::Me,
                from: phone.clone(),
                chat: None,
            })
        );
        assert_eq!(
            opened.made_from.definition().map(Definition::hash),
            Some(view.hash)
        );
    }
    let overview = reader.overview().await.unwrap();
    assert_eq!(overview.standing.in_progress, 1);
    assert_eq!(overview.standing.questions, 1);
    assert_eq!(overview.latest.len(), 1);
    assert_eq!(overview.latest[0].workflow, view.id);
    assert_eq!(overview.latest[0].last.run, run);
    assert_eq!(overview.latest[0].going, 1);
    assert!(overview.latest[0].needs_you);

    // Nobody at the window asked for a run or a list, so none was sent there:
    // not for the press, and not for anything that was read since.
    let page = reader.runs(&view.id, None, 10).await.unwrap();
    assert_eq!(page.runs.len(), 1);
    let sent = sovra.told_so_far();
    assert!(
        !sent.iter().any(|event| matches!(
            event,
            WorkflowEvent::Run { .. } | WorkflowEvent::Runs { .. }
        )),
        "{sent:?}"
    );

    // What was just answered reads as answered.
    let answered = reader
        .carry_out(WorkflowCommand::Answer {
            run: run.clone(),
            wait: asked.wait.clone(),
            answer: Answer::No,
            content: asked.content,
            by: on_the_phone(),
        })
        .await;
    assert_eq!(
        answered,
        WorkflowEvent::Answered {
            run,
            wait: asked.wait
        }
    );
    assert_eq!(reader.questions().await.unwrap().questions, []);
}

#[tokio::test]
async fn a_command_that_only_shows_something_answers_the_one_who_asked() {
    let sovra = Sovra::ready().await;
    let view = sovra.asking().await;
    let reader = sovra.runs.reader();
    let run = started(&reader, &view, "press-1").await;
    question(&reader).await;
    sovra.told_so_far();

    let WorkflowEvent::Run {
        run: opened,
        made_from: Some(MadeFrom::Kept(definition)),
    } = reader
        .carry_out(WorkflowCommand::OpenRun { run: run.clone() })
        .await
    else {
        panic!("the run is opened, with its workflow");
    };
    assert_eq!((opened.run, definition.hash()), (run.clone(), view.hash));
    let WorkflowEvent::Runs { runs } = reader
        .carry_out(WorkflowCommand::ListRuns {
            workflow: view.id.clone(),
        })
        .await
    else {
        panic!("the runs are listed");
    };
    assert_eq!(runs.runs.len(), 1);
    assert!(matches!(
        reader.carry_out(WorkflowCommand::ListQuestions).await,
        WorkflowEvent::Questions { questions, more: 0 } if questions.len() == 1
    ));
    let gone = reader
        .carry_out(WorkflowCommand::OpenRun {
            run: RunId::from("no-such-run"),
        })
        .await;
    assert!(
        matches!(&gone, WorkflowEvent::Refused(refusal) if refusal.kind == WhyNot::Gone),
        "{gone:?}"
    );
    assert_eq!(sovra.told_so_far(), [], "no screen heard of any of it");
}

#[tokio::test]
async fn runs_are_read_a_page_at_a_time_with_what_is_behind_each_page() {
    let sovra = Sovra::ready().await;
    let view = sovra.asking().await;
    let reader = sovra.runs.reader();
    for index in 0..5 {
        let run = started(&reader, &view, &format!("press-{index}")).await;
        question(&reader).await;
        let stopped = reader
            .carry_out(WorkflowCommand::StopRun {
                run: run.clone(),
                by: on_the_phone(),
            })
            .await;
        assert!(matches!(stopped, WorkflowEvent::Stopped { .. }));
        // The next press is skipped while this run is still on its way out.
        while reader.overview().await.unwrap().latest[0].going > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    let mut seen = Vec::new();
    let mut after = None;
    for (rows, older) in [(2, 3), (2, 1), (1, 0)] {
        let page = reader.runs(&view.id, after, 2).await.unwrap();
        assert_eq!((page.runs.len(), page.older), (rows, older));
        assert_eq!(page.next.is_none(), older == 0);
        seen.extend(page.runs.into_iter().map(|row| row.run));
        after = page.next;
    }
    let whole = reader.runs(&view.id, None, usize::MAX).await.unwrap();
    assert_eq!(
        whole
            .runs
            .iter()
            .map(|row| row.run.clone())
            .collect::<Vec<_>>(),
        seen
    );
    // Asking for none is asking for one, and a workflow nobody ran has none.
    assert_eq!(reader.runs(&view.id, None, 0).await.unwrap().runs.len(), 1);
    let none = reader
        .runs(&WorkflowId::from("never"), None, 5)
        .await
        .unwrap();
    assert_eq!((none.runs.len(), none.older, none.next), (0, 0, None));
}

#[tokio::test]
async fn a_sovra_that_is_starting_or_cannot_run_workflows_says_which() {
    async fn every_read(reader: &RunsReader) -> Vec<RunsNotRead> {
        let run = RunId::from("r");
        vec![
            reader.run(&run).await.unwrap_err(),
            reader
                .runs(&WorkflowId::from("w"), None, 5)
                .await
                .unwrap_err(),
            reader.questions().await.unwrap_err(),
            reader.overview().await.unwrap_err(),
        ]
    }
    let stop = || WorkflowCommand::StopEverything { by: on_the_phone() };

    // Its store has not arrived.
    let (giver, taker): (WorkflowStoreGiver, _) = workflow_store_handoff();
    let sovra = Sovra::start(Some(taker));
    let reader = sovra.runs.reader();
    assert_eq!(every_read(&reader).await, vec![RunsNotRead::Starting; 4]);
    let refused = reader.carry_out(stop()).await;
    assert_eq!(
        refused,
        WorkflowEvent::Refused(stop().refused(WhyNot::NotNow, STARTING_UP))
    );
    drop(giver);

    // It was given nothing to run them with.
    let sovra = Sovra::start(None);
    let reader = sovra.runs.reader();
    for why in every_read(&reader).await {
        assert!(matches!(why, RunsNotRead::Unavailable(_)), "{why:?}");
        assert_eq!(why.words(), "This copy of Sovra cannot run workflows.");
    }
    assert!(matches!(
        reader.carry_out(stop()).await,
        WorkflowEvent::Refused(refusal) if refusal.kind == WhyNot::NotNow
    ));

    // It has shut down.
    sovra.runs.stop().await;
    for why in every_read(&reader).await {
        assert!(matches!(why, RunsNotRead::Unavailable(_)), "{why:?}");
    }
    assert!(matches!(
        reader.carry_out(stop()).await,
        WorkflowEvent::Refused(refusal) if refusal.kind == WhyNot::NotNow
    ));
}

#[tokio::test]
async fn a_run_that_is_not_there_is_gone_and_not_a_failure() {
    let sovra = Sovra::ready().await;
    let reader = sovra.runs.reader();
    let why = reader.run(&RunId::from("no-such-run")).await.unwrap_err();
    assert_eq!(
        why,
        RunsNotRead::Gone("That run is no longer here.".to_owned())
    );
}

/// The helper's tools ask through the desk, which has no form for running,
/// stopping or answering. This type is private to the crate, so no other
/// crate can hold one; here, the helper's own files must not name it, nor the
/// service that hands it out.
#[test]
fn nothing_of_the_helpers_holds_the_persons_door() {
    let helpers = [
        include_str!("../../workflow_builder.rs"),
        include_str!("../../workflow_actions/mod.rs"),
    ];
    for source in helpers {
        for door in ["RunsReader", "WorkflowRuns", "WorkflowCommand", "RunDoor"] {
            assert!(!source.contains(door), "{door}");
        }
    }
}

// ---------------------------------------------------------------------------
// A set time that has come
// ---------------------------------------------------------------------------

/// What the loop's own tests cannot bring about for certain: the person does
/// something between the loop's last look and its asking for the start.
#[tokio::test]
async fn a_time_starts_what_it_was_planned_for_and_once() {
    let sovra = Sovra::ready().await;
    let on = sovra
        .asking_from(When::AtATime {
            cadence: StartTime::Daily { hour: 8, minute: 0 },
        })
        .await;
    let desk = sovra.desk.reader();
    let standing = desk.standing(&on.id).await.expect("the desk is read");
    let since = standing.set_time().expect("it has a set time").since;
    let reader = sovra.runs.reader();
    let runs = || async { reader.runs(&on.id, None, 10).await.expect("a page").runs };
    let (first, second) = (Timestamp(since.0 + 60_000), Timestamp(since.0 + 120_000));

    // It was planned for a turning on that is not the one now.
    let earlier = Timestamp(since.0 - 1);
    assert_eq!(
        sovra.due(&on.id, earlier, first).await,
        DueWent::TurnedAgain
    );
    assert_eq!(runs().await.len(), 0);

    let started = DueWent::Went(TurnWent::Started);
    assert_eq!(sovra.due(&on.id, since, first).await, started);
    question(&reader).await;
    // The run in the way of the first time is the one it started.
    assert_eq!(sovra.due(&on.id, since, first).await, started);
    assert_eq!(
        sovra.due(&on.id, since, second).await,
        DueWent::Went(TurnWent::NotStarted(WhyNotStarted::StillGoing))
    );
    let only = runs().await;
    assert_eq!(only.len(), 1);
    assert_eq!(
        only[0].started_by,
        Some(StartedBy::AtATime {
            due_at: first,
            held: None
        })
    );

    let by = PersonAt::ThisComputer;
    sovra.desk.send(DeskCommand::TurnOff {
        id: on.id.clone(),
        by: by.clone(),
    });
    assert_eq!(
        sovra.due(&on.id, since, second).await,
        DueWent::Went(TurnWent::NotStarted(WhyNotStarted::TurnedOff))
    );
    sovra.desk.send(DeskCommand::Delete {
        id: on.id.clone(),
        by,
    });
    assert_eq!(sovra.due(&on.id, since, second).await, DueWent::TurnedAgain);
    // Nobody asked to watch the run, so no screen was given it.
    let told = sovra.told_so_far();
    assert!(
        !told
            .iter()
            .any(|event| matches!(event, WorkflowEvent::Run { .. })),
        "{told:?}"
    );
}
