//! The order of the starts and the stops.
//!
//! Every press has a task of its own, and a start asks the desk for its
//! workflow first. So a stop can be with the driver before the start that was
//! pressed before it, and a run would begin although the person's last press
//! was a stop. Each start therefore hears of every stop that was pressed
//! after it, for as long as it is on its way. And it waits until the driver
//! has taken up the stops that were pressed before it, so that none of them
//! takes away what it began.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use sovra_core::workflow_desk::PersonAt;
use sovra_core::workflow_runs::{StopWhat, WorkflowCommand};
use sovra_core::workflows::{RunId, WorkflowId};
use tokio::sync::watch;

/// A stop, and where whoever pressed it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stop {
    pub(super) what: StopWhat,
    pub(super) by: PersonAt,
}

impl Stop {
    /// Whether it stops a run of `workflow`: any of them, or for `run` that
    /// one.
    fn stops(&self, workflow: &WorkflowId, run: Option<&RunId>) -> bool {
        match &self.what {
            StopWhat::Run(stopped) => run == Some(stopped),
            StopWhat::Workflow(of) | StopWhat::TurnedOff(of) => of == workflow,
            StopWhat::Everything => true,
        }
    }
}

/// The stops that were pressed after a start.
type Later = Mutex<Vec<Stop>>;

fn locked(later: &Later) -> MutexGuard<'_, Vec<Stop>> {
    later.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Every start and every stop whose task has not ended.
#[derive(Default)]
pub(super) struct OnTheirWay {
    starts: Vec<Weak<Later>>,
    /// Each closes once the driver has taken the stop up.
    stops: Vec<(Stop, watch::Receiver<()>)>,
}

/// Where one press stands among the others, for its task to hold.
#[derive(Default)]
pub(super) struct Place {
    /// What it starts a run of. None when it starts nothing.
    starts: Option<WorkflowId>,
    earlier: Vec<watch::Receiver<()>>,
    later: Arc<Later>,
    /// Held by a stop until the driver has taken it up.
    _stopping: Option<watch::Sender<()>>,
}

impl OnTheirWay {
    /// Takes up a command, in the order they were pressed.
    pub(super) fn place(&mut self, command: &WorkflowCommand) -> Place {
        match command {
            WorkflowCommand::RunNow { workflow, .. } | WorkflowCommand::TryNow { workflow, .. } => {
                self.start(workflow)
            }
            WorkflowCommand::StopRun { run, by } => self.stop(Stop {
                what: StopWhat::Run(run.clone()),
                by: by.clone(),
            }),
            WorkflowCommand::StopWorkflow { workflow, by } => self.stop(Stop {
                what: StopWhat::Workflow(workflow.clone()),
                by: by.clone(),
            }),
            WorkflowCommand::StopEverything { by } => self.stop(Stop {
                what: StopWhat::Everything,
                by: by.clone(),
            }),
            WorkflowCommand::ResumeEverything { .. }
            | WorkflowCommand::Answer { .. }
            | WorkflowCommand::FinishWaitNow { .. }
            | WorkflowCommand::OpenRun { .. }
            | WorkflowCommand::ListRuns { .. }
            | WorkflowCommand::MoreRuns { .. }
            | WorkflowCommand::ListQuestions => Place::default(),
        }
    }

    /// A start of `workflow`: a press, or its set time that has come.
    pub(super) fn start(&mut self, workflow: &WorkflowId) -> Place {
        self.forget_what_is_done();
        let place = Place {
            starts: Some(workflow.clone()),
            earlier: self
                .stops
                .iter()
                .filter(|(stop, _)| stop.stops(workflow, None))
                .map(|(_, taken_up)| taken_up.clone())
                .collect(),
            ..Place::default()
        };
        self.starts.push(Arc::downgrade(&place.later));
        place
    }

    /// A stop that was pressed, or a workflow that was turned off.
    pub(super) fn stop(&mut self, stop: Stop) -> Place {
        self.forget_what_is_done();
        for start in self.starts.iter().filter_map(Weak::upgrade) {
            locked(&start).push(stop.clone());
        }
        let (stopping, taken_up) = watch::channel(());
        self.stops.push((stop, taken_up));
        Place {
            _stopping: Some(stopping),
            ..Place::default()
        }
    }

    fn forget_what_is_done(&mut self) {
        self.starts.retain(|start| start.strong_count() > 0);
        self.stops
            .retain(|(_, taken_up)| taken_up.has_changed().is_ok());
    }
}

impl Place {
    /// Returns once the driver has taken up every stop that was pressed
    /// before this start.
    pub(super) async fn after_the_stops_before_it(&mut self) {
        for stop in &mut self.earlier {
            while stop.changed().await.is_ok() {}
        }
    }

    /// The stop that was pressed after this start, when there is one. `run`
    /// is the run that came of it, as far as one did.
    pub(super) fn stopped(&self, run: Option<&RunId>) -> Option<Stop> {
        let workflow = self.starts.as_ref()?;
        locked(&self.later)
            .iter()
            .find(|stop| stop.stops(workflow, run))
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use super::*;

    fn stop(what: StopWhat) -> Stop {
        Stop {
            what,
            by: PersonAt::ThisComputer,
        }
    }

    fn ready(what: impl Future<Output = ()>) -> bool {
        pin!(what).poll(&mut Context::from_waker(Waker::noop())) == Poll::Ready(())
    }

    #[test]
    fn a_start_hears_of_the_stops_after_it_that_are_about_it() {
        let (mine, other) = (WorkflowId::from("mine"), WorkflowId::from("other"));
        let (run, another) = (RunId::from("run"), RunId::from("another"));
        let all = [
            (StopWhat::Everything, true, true),
            (StopWhat::Workflow(mine.clone()), true, true),
            (StopWhat::TurnedOff(mine.clone()), true, true),
            (StopWhat::Run(run.clone()), false, true),
            (StopWhat::Workflow(other.clone()), false, false),
            (StopWhat::TurnedOff(other), false, false),
            (StopWhat::Run(another), false, false),
        ];
        for (what, before_it_began, once_it_began) in all {
            let mut on_their_way = OnTheirWay::default();
            let earlier = on_their_way.stop(stop(what.clone()));
            let start = on_their_way.start(&mine);
            assert_eq!(start.stopped(Some(&run)), None, "{what:?} came before");
            let _later = on_their_way.stop(stop(what.clone()));
            assert_eq!(start.stopped(None).is_some(), before_it_began, "{what:?}");
            assert_eq!(
                start.stopped(Some(&run)),
                once_it_began.then(|| stop(what.clone())),
                "{what:?}"
            );
            // A stop, and any other press, is stopped by nothing.
            assert_eq!(earlier.stopped(Some(&run)), None);
        }
    }

    #[test]
    fn a_start_waits_for_the_stops_before_it_that_are_about_it() {
        let (mine, other) = (WorkflowId::from("mine"), WorkflowId::from("other"));
        let mut on_their_way = OnTheirWay::default();
        let _unrelated = on_their_way.stop(stop(StopWhat::Workflow(other)));
        let stopping = on_their_way.stop(stop(StopWhat::Workflow(mine.clone())));
        let mut start = on_their_way.start(&mine);
        let _later = on_their_way.stop(stop(StopWhat::Everything));
        assert!(!ready(start.after_the_stops_before_it()));
        drop(stopping);
        assert!(ready(start.after_the_stops_before_it()));
    }

    #[test]
    fn what_is_done_is_forgotten() {
        let mine = WorkflowId::from("mine");
        let mut on_their_way = OnTheirWay::default();
        for _ in 0..10 {
            drop(on_their_way.start(&mine));
            drop(on_their_way.stop(stop(StopWhat::Everything)));
        }
        assert!(on_their_way.starts.len() <= 1);
        assert!(on_their_way.stops.len() <= 1);
    }
}
