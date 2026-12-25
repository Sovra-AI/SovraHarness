//! What is kept of runs that are over, and what goes.
//!
//! One task for the whole driver. It holds every workflow to the number of
//! runs that are kept ([`runs_to_forget`]), and it removes what is kept of the
//! runs of a workflow that a person deleted. It looks when a driver starts,
//! when a run ends and when a workflow is deleted, and sleeps in between.
//! Nothing waits for it, and a run is carried on whether or not it gets on.
//!
//! What it removes is gone for good, so it goes only by what is certain. A
//! workflow counts as deleted when the source of the workflows says that it
//! was ([`deleted_among`](super::DefinitionSource::deleted_among)), and never
//! because it could not be found or read. A run in progress is stopped and
//! ends as any other does before anything of it is removed.
//!
//! Each run is removed whole, in one transaction. Nothing is written down
//! about being half-way through a workflow's runs: a driver that starts looks
//! at every workflow, so whatever a closed Sovra left is finished then.

use std::collections::BTreeSet;
use std::sync::Arc;

use sovra_core::workflows::{
    Forget, Forgotten, MAX_RUNS_LISTED, RunId, WorkflowError, WorkflowId, runs_to_forget,
};
use tokio::sync::{broadcast, mpsc};

use super::driver::sleep_until;
use super::run::Shared;
use super::{Notice, RunChange};

/// What this task tells the supervisor.
pub(super) enum HistoryNote {
    /// A person deleted this workflow. Whatever of it is still going stops.
    Deleted(WorkflowId),
    /// Nothing is kept of this run any more.
    Forgotten(RunId),
}

/// Keeps the history within its limits until the supervisor has gone.
///
/// `notices` must be subscribed before the supervisor starts, so that no run
/// ends unheard.
pub(super) async fn keep_history(
    shared: Arc<Shared>,
    mut notices: broadcast::Receiver<Notice>,
    supervisor: mpsc::Sender<HistoryNote>,
) {
    let definitions = Arc::clone(&shared.ports.definitions);
    let retry_nap = shared.ports.settings.retry_nap;
    let mut history = History {
        shared,
        supervisor: supervisor.clone(),
        // What an earlier Sovra left undone, and runs from before there was a
        // limit.
        everything: true,
        look_at: BTreeSet::new(),
        deleted: BTreeSet::new(),
        told_to_stop: BTreeSet::new(),
    };
    let mut again = None;
    loop {
        if again.is_none()
            && history.has_work()
            && let Err(error) = history.tidy().await
        {
            tracing::warn!(%error, "what is kept of workflow runs could not be looked through; trying again");
            again = Some(tokio::time::Instant::now() + retry_nap);
        }
        tokio::select! {
            () = supervisor.closed() => return,
            notice = notices.recv() => match notice {
                Ok(notice) => history.noticed(notice),
                // The end of a run may be among what was missed.
                Err(broadcast::error::RecvError::Lagged(_)) => history.everything = true,
                Err(broadcast::error::RecvError::Closed) => return,
            },
            () = definitions.one_was_deleted() => history.everything = true,
            () = sleep_until(again), if again.is_some() => again = None,
        }
    }
}

struct History {
    shared: Arc<Shared>,
    supervisor: mpsc::Sender<HistoryNote>,
    /// Look at every workflow that has a run.
    everything: bool,
    /// Workflows to look at: a run of each has ended.
    look_at: BTreeSet<WorkflowId>,
    /// Workflows a person deleted, as far as this driver was told.
    deleted: BTreeSet<WorkflowId>,
    /// Those of them whose runs the supervisor was told to stop. It is told
    /// once and goes on by itself until the stop is in every journal.
    told_to_stop: BTreeSet<WorkflowId>,
}

impl History {
    fn has_work(&self) -> bool {
        self.everything || !self.look_at.is_empty()
    }

    fn noticed(&mut self, notice: Notice) {
        match notice {
            Notice::Run { workflow, what, .. } => match what {
                // A run that is set aside is over for good when its workflow
                // was deleted: that is looked at below.
                RunChange::Ended | RunChange::SetAside => {
                    self.look_at.insert(workflow);
                }
                RunChange::Started
                | RunChange::Queued
                | RunChange::Entry
                | RunChange::NeedsYou
                | RunChange::Forgotten => {}
            },
            Notice::NotRun { .. } | Notice::EverythingStopped { .. } | Notice::Missed { .. } => {}
        }
    }

    /// Does what there is to do. What a failure leaves undone is still there
    /// to do.
    async fn tidy(&mut self) -> Result<(), WorkflowError> {
        if self.everything {
            let ports = &self.shared.ports;
            let kept = ports.store.workflows_with_runs().await?;
            let of = kept.iter().map(|(workflow, _)| workflow.clone()).collect();
            let deleted = ports.definitions.deleted_among(of).await?;
            let most = ports.settings.runs_kept;
            self.look_at.extend(
                kept.into_iter()
                    .filter(|(workflow, runs)| deleted.contains(workflow) || *runs > most)
                    .map(|(workflow, _)| workflow),
            );
            self.deleted.extend(deleted);
            self.everything = false;
        }
        while let Some(workflow) = self.look_at.first().cloned() {
            if self.deleted.contains(&workflow) {
                self.forget_all(&workflow).await?;
            } else {
                self.keep_the_newest(&workflow).await?;
            }
            self.look_at.remove(&workflow);
        }
        Ok(())
    }

    /// Lets go of the first runs of a workflow that has more than are kept.
    async fn keep_the_newest(&self, workflow: &WorkflowId) -> Result<(), WorkflowError> {
        let ports = &self.shared.ports;
        let most = ports.settings.runs_kept;
        loop {
            let kept = ports.store.count_runs(workflow).await?;
            let too_many = usize::try_from(kept.saturating_sub(most)).unwrap_or(usize::MAX);
            if too_many == 0 {
                return Ok(());
            }
            let ended = ports.store.ended_runs(workflow, too_many).await?;
            let today = ports.clock.day_start(self.shared.now());
            let go = runs_to_forget(kept, most, &ended, today);
            if !self.forget_each(workflow, go).await? {
                return Ok(());
            }
        }
    }

    /// Removes everything kept of the runs of a workflow that was deleted. A
    /// run that is still going is told to stop, and its end brings this back.
    async fn forget_all(&mut self, workflow: &WorkflowId) -> Result<(), WorkflowError> {
        let store = Arc::clone(&self.shared.ports.store);
        let going: Vec<RunId> = store
            .runs_in_progress()
            .await?
            .into_iter()
            .filter(|(_, of)| of == workflow)
            .map(|(run, _)| run)
            .collect();
        if !going.is_empty() && !self.told_to_stop.contains(workflow) {
            let stop = HistoryNote::Deleted(workflow.clone());
            if self.supervisor.send(stop).await.is_ok() {
                self.told_to_stop.insert(workflow.clone());
            }
        }
        for run in going {
            if self.can_never_end(&run).await? {
                self.forget(workflow, run, Forget::EvenUnfinished).await?;
            }
        }
        loop {
            let ended = store.ended_runs(workflow, MAX_RUNS_LISTED).await?;
            let go = ended.into_iter().map(|run| run.run).collect();
            if !self.forget_each(workflow, go).await? {
                return Ok(());
            }
        }
    }

    /// Whether no driver can ever end this run: its journal does not add up,
    /// and takes no entry after a damaged one.
    ///
    /// A store says the same of a journal it cannot make sense of as of a
    /// read that failed. Taking the second for the first does no harm here:
    /// the workflow was deleted and its runs told to stop, so what is kept of
    /// this one goes a little sooner.
    async fn can_never_end(&self, run: &RunId) -> Result<bool, WorkflowError> {
        match self.shared.ports.store.load(run).await {
            Ok(stored) => Ok(stored.state().is_err()),
            Err(WorkflowError::NotFound(_)) => Ok(false),
            Err(error @ WorkflowError::Unavailable(_)) => Err(error),
            Err(_) => Ok(true),
        }
    }

    /// Forgets runs that are over. Whether any was.
    async fn forget_each(
        &self,
        workflow: &WorkflowId,
        runs: Vec<RunId>,
    ) -> Result<bool, WorkflowError> {
        let mut any = false;
        for run in runs {
            any |= self.forget(workflow, run, Forget::OnlyEnded).await?;
        }
        Ok(any)
    }

    /// Forgets one run and says so. Whether it is gone.
    async fn forget(
        &self,
        workflow: &WorkflowId,
        run: RunId,
        which: Forget,
    ) -> Result<bool, WorkflowError> {
        match self.shared.ports.store.forget_run(&run, which).await? {
            Forgotten::InProgress => return Ok(false),
            Forgotten::Gone => {}
        }
        tracing::info!(%run, %workflow, "what was kept of a workflow run was removed");
        // The supervisor having gone means there is nobody to tell.
        let _ = self
            .supervisor
            .send(HistoryNote::Forgotten(run.clone()))
            .await;
        self.shared.tell(Notice::Run {
            run,
            workflow: workflow.clone(),
            entries: 0,
            what: RunChange::Forgotten,
        });
        Ok(true)
    }
}
