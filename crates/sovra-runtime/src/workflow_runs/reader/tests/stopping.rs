//! The person's last press was a stop, so nothing runs: also when the desk
//! answers late and the stop is with the driver before the start is. And a
//! stop takes nothing away from what was started after it.

use sovra_core::workflow_runs::{RunAsked, StopWhat};

use super::watching::{Window, run_now};
use super::*;

const COMPUTER: PersonAt = PersonAt::ThisComputer;

/// How a stop may come in.
#[derive(Debug, Clone, Copy)]
enum StopFrom {
    TheWindow,
    ThePhone,
    /// Everything, and then workflows may run again.
    Everything,
}

fn stop_workflow(view: &WorkflowView, by: PersonAt) -> WorkflowCommand {
    WorkflowCommand::StopWorkflow {
        workflow: view.id.clone(),
        by,
    }
}

impl Window {
    async fn is_told_stopped(&self) -> StopWhat {
        self.sovra
            .told(|event| match event {
                Event::Workflow(WorkflowEvent::Stopped { what, .. }) => Some(what.clone()),
                _ => None,
            })
            .await
    }

    /// Carries out a stop from `from`, and returns once whoever pressed it
    /// has been told that it is done.
    async fn is_stopped_from(&self, from: StopFrom) {
        let view = &self.first;
        match from {
            StopFrom::TheWindow => self.sends(stop_workflow(view, COMPUTER)),
            StopFrom::ThePhone => {
                let answer = self
                    .sovra
                    .runs
                    .reader()
                    .carry_out(stop_workflow(view, on_the_phone()))
                    .await;
                assert!(
                    matches!(answer, WorkflowEvent::Stopped { .. }),
                    "{answer:?}"
                );
            }
            StopFrom::Everything => {
                self.sends(WorkflowCommand::StopEverything { by: COMPUTER });
                let stop = self
                    .sovra
                    .told(|event| match event {
                        Event::Workflow(WorkflowEvent::Standing(standing)) => {
                            standing.everything_stopped.clone()
                        }
                        _ => None,
                    })
                    .await;
                self.sends(WorkflowCommand::ResumeEverything {
                    stop: stop.stop,
                    by: COMPUTER,
                    unreadable_too: false,
                });
                self.sovra
                    .told(|event| match event {
                        Event::Workflow(WorkflowEvent::Resumed) => Some(()),
                        _ => None,
                    })
                    .await;
                return;
            }
        }
        self.is_told_stopped().await;
    }

    /// Everything that is told from now on, until nothing more is.
    async fn is_told(&self) -> Vec<WorkflowEvent> {
        tokio::time::sleep(GATHER * 4).await;
        self.sovra.told_so_far()
    }

    /// Why the starts of `workflow` that did not happen did not.
    async fn not_started(&self, workflow: &WorkflowId) -> Vec<String> {
        let page = self.sovra.runs.reader().runs(workflow, None, 5).await;
        let not_run = page.expect("the list is given").not_run;
        not_run.into_iter().map(|row| row.why).collect()
    }

    fn runs_going(&self) -> usize {
        let rows = self.store.rows();
        let going = rows
            .runs
            .values()
            .filter(|kept| kept.index.in_progress && kept.workflow == self.first.id);
        going.count()
    }
}

/// The one thing said of the press: that it was stopped, and as what kind.
/// Nothing says that anything started, waits or goes on.
fn only_says_stopped(told: &[WorkflowEvent], asked: RunAsked) -> WhyNot {
    let mut said = Vec::new();
    for event in told {
        if let WorkflowEvent::Refused(refusal) = event {
            said.push(refusal.clone());
        }
        let goes_on = matches!(event, WorkflowEvent::Run { run, .. } if run.in_progress);
        let answers = matches!(
            event,
            WorkflowEvent::StartAnswered { .. }
                | WorkflowEvent::TryAnswered { .. }
                | WorkflowEvent::Failed { .. }
        );
        assert!(!goes_on && !answers, "{event:?}");
    }
    let [only] = said.as_slice() else {
        panic!("one answer to one press: {told:?}");
    };
    assert_eq!((only.asked, only.reason.as_str()), (asked, "Stopped."));
    only.kind
}

#[tokio::test]
async fn a_start_the_desk_answers_after_a_later_stop_never_begins() {
    for (from, kind) in [
        (StopFrom::TheWindow, WhyNot::Changed),
        (StopFrom::ThePhone, WhyNot::Changed),
        (StopFrom::Everything, WhyNot::Stopped),
    ] {
        for asked in [RunAsked::Run, RunAsked::Try] {
            let window = Window::open().await;
            tokio::time::sleep(GATHER * 2).await;
            window.sovra.desk_is_late();
            let view = &window.first;
            window.sends(if asked == RunAsked::Try {
                WorkflowCommand::TryNow {
                    workflow: view.id.clone(),
                    seen: view.hash,
                    press: "press-1".to_owned(),
                    by: COMPUTER,
                }
            } else {
                run_now(view, "press-1", COMPUTER)
            });
            // The driver has the stop, and whoever pressed it knows, before
            // the desk has said a word about the start.
            window.is_stopped_from(from).await;
            window.sovra.desk_answers();

            let told = window.is_told().await;
            assert_eq!(only_says_stopped(&told, asked), kind, "{from:?}");
            assert!(
                window
                    .store
                    .rows()
                    .runs
                    .values()
                    .all(|kept| kept.workflow != view.id),
                "{from:?}: a run began"
            );

            // A press of **Run** that a stop came before is listed, with what
            // was so then. A try is no start of the workflow.
            let listed = window.not_started(&view.id).await;
            let why = match from {
                StopFrom::TheWindow | StopFrom::ThePhone => "It was stopped before it began.",
                StopFrom::Everything => "Every workflow was stopped then.",
            };
            if asked == RunAsked::Try {
                assert_eq!(listed, [""; 0], "{from:?}");
            } else {
                assert_eq!(listed, [why], "{from:?}");
            }
        }
    }
}

#[tokio::test]
async fn a_start_that_was_already_with_the_driver_is_stopped_at_once() {
    let window = Window::open().await;
    tokio::time::sleep(GATHER * 2).await;
    window.store.starts.shut();
    window.presses_run(&window.first, "press-1");
    window.store.starts.holds_somebody().await;
    window.sends(stop_workflow(&window.first, COMPUTER));
    window.takes_everything_up().await;
    window.store.starts.open();

    let told = window.is_told().await;
    let stopped = |event: &&WorkflowEvent| matches!(event, WorkflowEvent::Stopped { .. });
    assert_eq!(told.iter().filter(stopped).count(), 1);
    only_says_stopped(&told, RunAsked::Run);
    assert_eq!(window.runs_going(), 0);
    // The run that came of it is named, for the line in the chat the name was
    // sent in to lead to.
    let named = told.iter().find_map(|event| match event {
        WorkflowEvent::Refused(refusal) => refusal.run.clone(),
        _ => None,
    });
    let rows = window.store.rows();
    let began = rows
        .runs
        .iter()
        .find(|(_, kept)| kept.workflow == window.first.id);
    assert_eq!(named.as_ref(), began.map(|(run, _)| run));
    assert!(named.is_some());
}

/// Nobody pressed the start, so nobody hears of it: the history of the run says
/// that it was stopped, and from where.
#[tokio::test]
async fn a_stop_also_stops_the_run_that_a_set_time_was_starting() {
    for everything in [false, true] {
        // Each has a Sovra of its own. A moment after a run ended the service asks the
        // driver what there is to tell, and a driver that stands at the shut store
        // would keep it from taking up the stop.
        let store = Arc::<InMemory>::default();
        let sovra = Sovra::ready_with(Arc::clone(&store)).await;
        let on = sovra
            .asking_from(When::AtATime {
                cadence: StartTime::Daily { hour: 8, minute: 0 },
            })
            .await;
        let stop = if everything {
            WorkflowCommand::StopEverything { by: on_the_phone() }
        } else {
            stop_workflow(&on, on_the_phone())
        };
        let reader = sovra.runs.reader();
        let standing = sovra.desk.reader().standing(&on.id).await;
        let since = standing.unwrap().set_time().unwrap().since;
        store.starts.shut();
        let due_at = Timestamp(since.0 + 60_000);
        let (went, ()) = tokio::join!(sovra.due(&on.id, since, due_at), async {
            store.starts.holds_somebody().await;
            sovra.runs.send(stop);
            tokio::time::timeout(Duration::from_secs(30), async {
                while !sovra.runs.messages.is_empty() {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("the service takes up the stop while the store is slow");
            store.starts.open();
        });
        assert_eq!(went, DueWent::Went(TurnWent::Started));
        let newest = loop {
            let newest = reader.runs(&on.id, None, 1).await.unwrap().runs.remove(0);
            if !newest.in_progress {
                break newest;
            }
            assert!(!newest.needs_you, "it went on to its question");
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        assert_eq!(newest.started_by, Some(StartedBy::AtATime { due_at }));
        assert_eq!(newest.status, "You stopped it, from \"Sam's phone\".");
    }
}

#[tokio::test]
async fn a_stop_that_comes_once_the_run_has_begun_is_not_followed_by_it_has_started() {
    let window = Window::open().await;
    tokio::time::sleep(GATHER * 2).await;
    window.store.starts.shut();
    window.presses_run(&window.first, "press-1");
    window.store.starts.holds_somebody().await;
    // The run begins, and the desk is asked once more whether the workflow is
    // still on. That is when the person presses Stop.
    window.sovra.desk_is_late();
    window.store.asks.shut();
    window.store.starts.open();
    window.store.asks.holds_somebody().await;
    window.sends(stop_workflow(&window.first, COMPUTER));
    window.takes_everything_up().await;
    window.store.asks.open();
    window.is_told_stopped().await;
    window.sovra.desk_answers();

    let told = window.is_told().await;
    only_says_stopped(&told, RunAsked::Run);
    assert_eq!(window.runs_going(), 0);
}

#[tokio::test]
async fn a_workflow_turned_off_and_on_again_after_the_start_does_not_run() {
    let window = Window::open().await;
    tokio::time::sleep(GATHER * 2).await;
    let view = &window.first;
    // The driver has the start, and the desk turns the workflow off and on
    // again before the driver has said how it went.
    window.store.starts.shut();
    window.presses_run(view, "press-1");
    window.store.starts.holds_somebody().await;
    window.sovra.desk.send(DeskCommand::TurnOff {
        id: view.id.clone(),
        by: COMPUTER,
    });
    window
        .sovra
        .person(DeskCommand::TurnOn {
            id: view.id.clone(),
            seen: view.hash,
            by: COMPUTER,
            agreed: true,
        })
        .await;
    tokio::time::sleep(GATHER).await;
    window.store.starts.open();
    let told = window.is_told().await;
    assert_eq!(window.runs_going(), 0);
    let started = |event: &WorkflowEvent| matches!(event, WorkflowEvent::StartAnswered { .. });
    assert!(!told.iter().any(started), "{told:?}");
}

#[tokio::test]
async fn a_stop_takes_nothing_away_from_what_is_started_after_it() {
    let window = Window::open().await;
    tokio::time::sleep(GATHER * 2).await;
    let view = &window.first;
    // Every way to stop it, one after another, and nobody waits for any of
    // them to be done.
    window.sends(stop_workflow(view, COMPUTER));
    window.sends(stop_workflow(view, on_the_phone()));
    window.sovra.desk.send(DeskCommand::TurnOff {
        id: view.id.clone(),
        by: COMPUTER,
    });
    window
        .sovra
        .person(DeskCommand::TurnOn {
            id: view.id.clone(),
            seen: view.hash,
            by: COMPUTER,
            agreed: true,
        })
        .await;
    window.presses_run(view, "press-1");
    window.starts("press-1").await;
    let told = window.is_told().await;
    assert_eq!(window.runs_going(), 1, "{told:?}");
}
