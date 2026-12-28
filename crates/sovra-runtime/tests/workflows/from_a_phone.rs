//! What a person does from a paired phone is theirs, and the history says
//! where they were: an answer, a stop of any reach, a start and a try. First
//! through the driver, then through the runtime's `Client`, where a command
//! says at this computer or on which phone it was given.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use async_trait::async_trait;
use sovra_core::workflow_desk::{DeskCommand, DeskEvent, PersonAt, Proposer, WorkflowView};
use sovra_core::workflow_runs::{
    StartAnswer, WAITS_FOR_A_STOPPED_RUN, WorkflowCommand, WorkflowEvent,
};
use sovra_core::workflows::{
    ActedFrom, ActionCall, ActionName, ActionOutcome, ActionRunner, Answer, Definition, Edit,
    Outcome, RunEvent, RunId, SequenceRef, Slot, StartedBy, Step, StopReason, Value, WaitOpened,
    Who, WorkflowId, builtin_actions,
};
use sovra_core::{AgentConfig, Command, Event};
use sovra_runtime::workflows::{StartOutcome, StartTrigger, TrialStarted};
use sovra_runtime::{
    Client, RuntimeServices, WorkflowActions, WorkflowServices, WorkflowStoreTaker,
};
use tokio::sync::Notify;

use super::support::{
    CrashPoint, Cue, Disk, Life, Rig, Store, act, all_waiting, ask, ended, everything_stopped,
    kinds, let_run_again, question, tell, text, until, workflow,
};
use crate::workflow_desk::{Events, recv, stop, try_it, wait_ready};

const PHONE: &str = "Sam's phone";

fn phone() -> ActedFrom {
    ActedFrom::phone(PHONE)
}

fn asks(id: &str) -> Definition {
    workflow(id, vec![ask("ask"), tell("tell")])
}

fn stopped_from(from: ActedFrom) -> Outcome {
    Outcome::Stopped {
        why: StopReason::ByPerson { by: Who::Me, from },
    }
}

/// Where the person was, for each thing a person did in this run: its start,
/// then every answer and stop, in order.
fn places(disk: &Disk, run: &RunId) -> Vec<(&'static str, ActedFrom)> {
    disk.events(run)
        .into_iter()
        .filter_map(|event| match event {
            RunEvent::Started {
                started_by:
                    StartedBy::ByHand {
                        by: Who::Me,
                        from,
                        chat: None,
                    },
                ..
            } => Some(("started", from)),
            RunEvent::WaitAnswered {
                by: Who::Me, from, ..
            } => Some(("answered", from)),
            RunEvent::Stopped { by: Who::Me, from } => Some(("stopped", from)),
            _ => None,
        })
        .collect()
}

// ---- through the driver ----

#[tokio::test]
async fn an_answer_from_a_phone_counts_and_the_run_says_where_it_came_from() {
    let rig = Rig::with(asks("hello"));
    let driver = rig.driver().await;

    // A yes: the question is put to the person, and they are that person on
    // their phone too.
    let run = rig.press(&driver, "hello", "press-1").await;
    let asked = question(&driver, &run).await;
    driver
        .answer(
            &run,
            asked.wait.clone(),
            Who::Me,
            phone(),
            Answer::Yes,
            asked.content,
        )
        .await
        .unwrap();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_eq!(
        places(&rig.disk, &run),
        [("started", ActedFrom::ThisComputer), ("answered", phone())]
    );

    // A no: the sentence says so.
    let run = rig.press(&driver, "hello", "press-2").await;
    let asked = question(&driver, &run).await;
    driver
        .answer(
            &run,
            asked.wait.clone(),
            Who::Me,
            phone(),
            Answer::No,
            asked.content,
        )
        .await
        .unwrap();
    ended(&driver, &run).await;
    assert_eq!(
        driver.run(&run).await.unwrap().status_words(),
        "You said no from \"Sam's phone\", so it ended."
    );
}

#[tokio::test]
async fn a_stop_from_a_phone_says_so_whether_it_stops_one_run_or_a_workflow() {
    let rig = Rig::with(asks("hello"));
    let driver = rig.driver().await;

    let run = rig.press(&driver, "hello", "press-1").await;
    question(&driver, &run).await;
    driver.stop_run(&run, Who::Me, phone()).await.unwrap();
    assert_eq!(ended(&driver, &run).await, stopped_from(phone()));
    assert_eq!(
        driver.run(&run).await.unwrap().status_words(),
        "You stopped it, from \"Sam's phone\"."
    );

    let run = rig.press(&driver, "hello", "press-2").await;
    question(&driver, &run).await;
    driver
        .stop_workflow(&WorkflowId::from("hello"), Who::Me, phone())
        .await
        .unwrap();
    assert_eq!(ended(&driver, &run).await, stopped_from(phone()));
}

#[tokio::test]
async fn everything_stopped_from_a_phone_is_remembered_with_the_phone() {
    let rig = Rig::with(asks("one"));
    // Two entries bring the run to its question. The third records that
    // everything is stopped, and the driver dies on it before the run hears.
    let life = Life::until(CrashPoint::AfterWrite(3));
    let run = {
        let driver = rig.driver_for(&life).await;
        let run = rig.press(&driver, "one", "press-1").await;
        question(&driver, &run).await;
        tokio::select! {
            () = life.died() => {}
            _ = driver.stop_everything(Who::Me, phone()) => life.died().await,
        }
        run
    };

    // The next Sovra knows where it was stopped from, and stops the run that
    // was left as that same stop.
    let driver = rig.driver().await;
    assert_eq!(
        everything_stopped(&driver).await,
        Some((Who::Me, Some(phone())))
    );
    assert_eq!(ended(&driver, &run).await, stopped_from(phone()));

    let_run_again(&driver).await;
    assert_eq!(everything_stopped(&driver).await, None);
    // At this computer it is remembered as that.
    driver
        .stop_everything(Who::Me, ActedFrom::ThisComputer)
        .await
        .unwrap();
    assert_eq!(
        everything_stopped(&driver).await,
        Some((Who::Me, Some(ActedFrom::ThisComputer)))
    );
}

#[tokio::test]
async fn a_run_and_a_try_started_from_a_phone_say_so_in_their_first_entry() {
    let rig = Rig::with(asks("hello"));
    let driver = rig.driver().await;
    let mut request = rig.request("hello", "press-1");
    request.trigger = StartTrigger::ByHand {
        press: "press-1".to_owned(),
        by: Who::Me,
        from: phone(),
        chat: None,
    };
    driver.start_run(request).await.unwrap();
    let mut tried = rig.trial("hello", "press-1");
    tried.from = phone();
    let TrialStarted::Started { run: tried } = driver.start_trial(tried).await.unwrap() else {
        panic!("this press starts a try");
    };
    all_waiting(&driver).await;
    let runs = rig.disk.runs();
    assert_eq!(runs.len(), 2);
    assert!(runs.contains(&tried));
    for run in runs {
        assert_eq!(places(&rig.disk, &run), [("started", phone())]);
    }
}

/// Stop, Run, Stop and Run again, all on the phone, while the last step of the
/// first run is still being carried out.
#[tokio::test]
async fn stop_and_run_on_a_phone_mean_both_and_a_second_stop_there_takes_the_start_away() {
    let rig = Rig::with(workflow("two", vec![tell("first"), tell("second")]));
    rig.world.cue("test.tell", [Cue::Hold]);
    let driver = rig.driver().await;
    let first = rig.press(&driver, "two", "press-1").await;
    until("the first step to be called", async || {
        (rig.world.calls().len() == 1).then_some(())
    })
    .await;
    let pressed_there = async |press: &str| {
        let mut request = rig.request("two", press);
        request.trigger = StartTrigger::ByHand {
            press: press.to_owned(),
            by: Who::Me,
            from: phone(),
            chat: None,
        };
        match driver.start_run(request).await {
            Ok(StartOutcome::Queued { run }) => run,
            other => panic!("the press was to wait for the stopped run: {other:?}"),
        }
    };

    driver.stop_run(&first, Who::Me, phone()).await.unwrap();
    let taken_away = pressed_there("press-2").await;
    driver.stop_run(&first, Who::Me, phone()).await.unwrap();
    assert_eq!(ended(&driver, &taken_away).await, stopped_from(phone()));
    assert_eq!(
        places(&rig.disk, &taken_away),
        [("started", phone()), ("stopped", phone())]
    );
    let last = pressed_there("press-3").await;

    rig.world.let_go();
    assert_eq!(ended(&driver, &first).await, stopped_from(phone()));
    assert_eq!(ended(&driver, &last).await, Outcome::Done);
    assert_eq!(places(&rig.disk, &last), [("started", phone())]);
    let callers: Vec<RunId> = rig.world.calls().into_iter().map(|seen| seen.run).collect();
    assert_eq!(callers, [first, last.clone(), last]);
}

// ---- through the runtime's `Client` ----

/// Carries every action out by saying that it happened.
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

/// Holds the first action it is given until it is let go, and carries every
/// other one out at once.
struct HoldsTheFirst {
    held: AtomicBool,
    /// Told when the first action is being carried out.
    called: mpsc::Sender<RunId>,
    let_go: Arc<Notify>,
}

#[async_trait]
impl ActionRunner for HoldsTheFirst {
    fn actions(&self) -> Vec<ActionName> {
        SaysYes.actions()
    }

    async fn carry_out(&self, call: &ActionCall) -> ActionOutcome {
        if !self.held.swap(true, Ordering::SeqCst) {
            self.called.send(call.run.clone()).expect("the test hears");
            self.let_go.notified().await;
        }
        SaysYes.carry_out(call).await
    }
}

/// A running Sovra, reached as a screen or a phone reaches it.
struct Sovra {
    client: Client,
    events: Events,
    disk: Arc<Disk>,
}

impl Sovra {
    fn start() -> Self {
        Self::start_with(Arc::new(SaysYes))
    }

    fn start_with(runner: Arc<dyn ActionRunner>) -> Self {
        let disk = Arc::new(Disk::default());
        let store = Arc::new(Store::on(&disk, &Life::long()));
        let client = sovra_runtime::start_with_services(
            "9.9.9",
            AgentConfig::default(),
            RuntimeServices {
                workflows: Some(WorkflowServices::new(
                    WorkflowStoreTaker::ready(store),
                    WorkflowActions::Runner(runner),
                )),
                ..RuntimeServices::default()
            },
        )
        .expect("the runtime starts");
        let events = client.events();
        wait_ready(&events);
        let sovra = Self {
            client,
            events,
            disk,
        };
        // Told once the driver is up. Until then every command is refused.
        sovra.told(|event| matches!(event, WorkflowEvent::Standing(_)).then_some(()));
        sovra
    }

    /// The next event about runs that `pick` takes.
    fn told<T>(&self, pick: impl Fn(&WorkflowEvent) -> Option<T>) -> T {
        loop {
            if let Event::Workflow(event) = recv(&self.events)
                && let Some(found) = pick(&event)
            {
                return found;
            }
        }
    }

    fn send(&self, command: WorkflowCommand) {
        self.client
            .send(Command::Workflow(command))
            .expect("the runtime takes run commands");
    }

    fn desk(&self, command: DeskCommand) -> Box<WorkflowView> {
        self.client
            .send(Command::WorkflowDesk(command))
            .expect("the runtime takes desk commands");
        loop {
            if let Event::WorkflowDesk(event) = recv(&self.events) {
                match event {
                    DeskEvent::Created { view, .. }
                    | DeskEvent::Changed { view, .. }
                    | DeskEvent::TurnedOn { view } => return view,
                    other => panic!("the desk does as it is asked: {other:?}"),
                }
            }
        }
    }

    /// A workflow with these steps that is on.
    fn turned_on(&self, steps: Vec<Step>) -> Box<WorkflowView> {
        let made = self.desk(DeskCommand::CreateDraft {
            request_id: 1,
            title: "Morning note".to_owned(),
            description: String::new(),
            by: Proposer::Person,
            chat: None,
        });
        let edits = steps
            .into_iter()
            .enumerate()
            .map(|(index, step)| Edit::AddStep {
                at: Slot::new(SequenceRef::Top, index),
                step,
            })
            .collect();
        let built = self.desk(DeskCommand::ApplyEdits {
            id: made.id.clone(),
            edits,
            by: Proposer::Person,
            from: PersonAt::ThisComputer,
        });
        // A workflow is tried once before it is turned on.
        let built = try_it(&self.client, &self.events, &built).expect("the try is noted");
        self.desk(DeskCommand::TurnOn {
            id: built.id.clone(),
            seen: built.hash,
            by: PersonAt::ThisComputer,
            agreed: true,
        })
    }

    /// Presses **Run** on the phone, and gives back the run and its question.
    fn started_on_the_phone(&self, view: &WorkflowView, press: &str) -> (RunId, WaitOpened) {
        // A press is skipped while a run that nobody stopped is still on its
        // way out, so it is made again, under a name of its own each time.
        // Behind one that was stopped it waits, and begins by itself.
        let run = (0..1_000)
            .find_map(|again| {
                let press = format!("{press}-{again}");
                self.send(WorkflowCommand::RunNow {
                    workflow: view.id.clone(),
                    seen: view.hash,
                    press: press.clone(),
                    by: on_the_phone(),
                    scheduled_too: false,
                    agreed: false,
                    chat: None,
                });
                self.told(|event| match event {
                    WorkflowEvent::StartAnswered {
                        press: of, answer, ..
                    } if *of == press => match answer {
                        StartAnswer::Started { run } | StartAnswer::Queued { run } => {
                            Some(Some(run.clone()))
                        }
                        StartAnswer::Skipped => Some(None),
                        other => panic!("the press is taken or skipped: {other:?}"),
                    },
                    _ => None,
                })
            })
            .expect("the run before this press ends");
        // The question may have been told of before the start was answered, so
        // it is asked for.
        self.send(WorkflowCommand::ListQuestions);
        self.told(|event| match event {
            WorkflowEvent::Questions { questions, .. } => questions
                .iter()
                .any(|question| question.run == run)
                .then_some(()),
            _ => None,
        });
        let opened = self
            .disk
            .events(&run)
            .into_iter()
            .find_map(|event| match event {
                RunEvent::WaitOpened(opened) => Some(opened),
                _ => None,
            })
            .expect("the question is in the journal");
        (run, opened)
    }

    fn stopped(&self) {
        self.told(|event| matches!(event, WorkflowEvent::Stopped { .. }).then_some(()));
    }
}

fn on_the_phone() -> PersonAt {
    PersonAt::Phone {
        device: PHONE.to_owned(),
    }
}

#[test]
fn a_command_given_on_a_phone_is_written_down_as_given_there() {
    let sovra = Sovra::start();
    let on = sovra.turned_on(vec![ask("ask")]);

    // Run on the phone, and answered there.
    let (run, asked) = sovra.started_on_the_phone(&on, "press-1");
    sovra.send(WorkflowCommand::Answer {
        run: run.clone(),
        wait: asked.wait.clone(),
        answer: Answer::No,
        content: asked.content,
        by: on_the_phone(),
    });
    sovra.told(|event| matches!(event, WorkflowEvent::Answered { .. }).then_some(()));
    assert_eq!(
        places(&sovra.disk, &run),
        [("started", phone()), ("answered", phone())]
    );

    // Each stop there is, one after the other. The workflow's own run of the
    // press before has ended, so each press starts a run.
    let stops = [
        |run: &RunId, _: &WorkflowId| WorkflowCommand::StopRun {
            run: run.clone(),
            by: on_the_phone(),
        },
        |_: &RunId, workflow: &WorkflowId| WorkflowCommand::StopWorkflow {
            workflow: workflow.clone(),
            by: on_the_phone(),
        },
        |_: &RunId, _: &WorkflowId| WorkflowCommand::StopEverything { by: on_the_phone() },
    ];
    for (index, stop) in stops.into_iter().enumerate() {
        let (run, _) = sovra.started_on_the_phone(&on, &format!("stop-{index}"));
        sovra.send(stop(&run, &on.id));
        sovra.stopped();
        assert_eq!(
            places(&sovra.disk, &run),
            [("started", phone()), ("stopped", phone())],
            "stop {index}"
        );
    }
    stop(&sovra.client, &sovra.events);
}

#[test]
fn a_run_pressed_after_a_stop_says_what_it_waits_for_and_then_begins() {
    let (called, first_call) = mpsc::channel();
    let let_go = Arc::new(Notify::new());
    let sovra = Sovra::start_with(Arc::new(HoldsTheFirst {
        held: AtomicBool::new(false),
        called,
        let_go: Arc::clone(&let_go),
    }));
    let on = sovra.turned_on(vec![
        act("say", "chat.say", [("text", text("Starting"))]),
        ask("ask"),
    ]);
    let press = |press: &str| {
        sovra.send(WorkflowCommand::RunNow {
            workflow: on.id.clone(),
            seen: on.hash,
            press: press.to_owned(),
            by: on_the_phone(),
            scheduled_too: false,
            agreed: false,
            chat: None,
        });
        sovra.told(|event| match event {
            WorkflowEvent::StartAnswered {
                press: of, answer, ..
            } if of == press => Some(answer.clone()),
            _ => None,
        })
    };
    let StartAnswer::Started { run: first } = press("press-1") else {
        panic!("nothing else is going");
    };
    let held = first_call
        .recv_timeout(Duration::from_secs(10))
        .expect("the first step is carried out");
    assert_eq!(held, first);
    sovra.send(WorkflowCommand::StopRun {
        run: first.clone(),
        by: on_the_phone(),
    });
    sovra.stopped();

    let StartAnswer::Queued { run: second } = press("press-2") else {
        panic!("the press waits for the run that was stopped");
    };
    sovra.send(WorkflowCommand::OpenRun {
        run: second.clone(),
    });
    let status = sovra.told(|event| match event {
        WorkflowEvent::Run { run, .. } if run.run == second && run.waiting_its_turn => {
            Some(run.status.clone())
        }
        _ => None,
    });
    assert_eq!(status, WAITS_FOR_A_STOPPED_RUN);
    assert_eq!(kinds(&sovra.disk.events(&second)), ["started"]);

    let_go.notify_one();
    sovra.told(|event| match event {
        WorkflowEvent::Questions { questions, .. } => questions
            .iter()
            .any(|question| question.run == second)
            .then_some(()),
        _ => None,
    });
    assert_eq!(
        kinds(&sovra.disk.events(&first)),
        ["started", "planned", "stopped", "finished-step", "ended"]
    );
    assert_eq!(places(&sovra.disk, &second), [("started", phone())]);
    stop(&sovra.client, &sovra.events);
}

#[test]
fn a_workflow_turned_off_on_a_phone_says_so_in_the_runs_it_stops() {
    let sovra = Sovra::start();
    let on = sovra.turned_on(vec![ask("ask")]);
    let (run, _) = sovra.started_on_the_phone(&on, "press-1");
    sovra
        .client
        .send(Command::WorkflowDesk(DeskCommand::TurnOff {
            id: on.id.clone(),
            by: on_the_phone(),
        }))
        .expect("the runtime takes desk commands");
    sovra.stopped();
    assert_eq!(
        places(&sovra.disk, &run),
        [("started", phone()), ("stopped", phone())]
    );
    stop(&sovra.client, &sovra.events);
}

#[test]
fn a_command_given_at_this_computer_adds_nothing_to_the_history() {
    let sovra = Sovra::start();
    let on = sovra.turned_on(vec![ask("ask")]);
    sovra.send(WorkflowCommand::RunNow {
        workflow: on.id.clone(),
        seen: on.hash,
        press: "press-1".to_owned(),
        by: PersonAt::ThisComputer,
        scheduled_too: false,
        agreed: false,
        chat: None,
    });
    let run = sovra.told(|event| match event {
        WorkflowEvent::StartAnswered {
            answer: StartAnswer::Started { run },
            ..
        } => Some(run.clone()),
        _ => None,
    });
    sovra.send(WorkflowCommand::StopRun {
        run: run.clone(),
        by: PersonAt::ThisComputer,
    });
    sovra.stopped();
    let saved = serde_json::to_string(&sovra.disk.journal(&run)).unwrap();
    assert!(!saved.contains(r#""from""#), "{saved}");
    stop(&sovra.client, &sovra.events);
}

/// The wait in these tests is only for a journal to catch up, so it is short.
#[tokio::test]
async fn the_first_of_two_stops_keeps_its_place() {
    let rig = Rig::with(asks("hello"));
    let driver = rig.driver().await;
    let run = rig.press(&driver, "hello", "press-1").await;
    question(&driver, &run).await;
    let (first, second) = tokio::join!(
        driver.stop_run(&run, Who::Me, phone()),
        driver.stop_run(&run, Who::Me, ActedFrom::ThisComputer),
    );
    first.unwrap();
    // The second joined the first, or came when the run was already over.
    drop(second);
    until("the run to end", async || {
        rig.disk
            .events(&run)
            .iter()
            .any(|event| matches!(event, RunEvent::Finished { .. }))
            .then_some(())
    })
    .await;
    assert_eq!(
        places(&rig.disk, &run),
        [("started", ActedFrom::ThisComputer), ("stopped", phone())]
    );
}
