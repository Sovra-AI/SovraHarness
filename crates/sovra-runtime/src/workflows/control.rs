//! Where "stop everything" is remembered, so that it holds after a restart.
//!
//! The store port keeps runs and nothing else: it has no place for a setting.
//! So the driver keeps this one as a run. Stopping everything starts a marker
//! run of a workflow no person can make, and letting workflows run again ends
//! it. While a marker run is in progress, everything is stopped. It is written
//! in one transaction like any start, it is found again by the same query that
//! finds unfinished runs, and nobody ever carries it forward.

use std::collections::BTreeMap;

use sovra_core::Timestamp;
use sovra_core::group::ContentHash;
use sovra_core::workflow_runs::EverythingStopped;
use sovra_core::workflows::{
    ActedFrom, DefinitionHash, Outcome, RunEvent, RunId, RunIndex, RunState, StartClaim, StartedBy,
    TriggerEventId, Who, WorkflowError, WorkflowId, WorkflowStore,
};

use super::signals::StoppedBy;

/// The workflow a marker run belongs to. A workflow a person makes can only
/// use small letters, digits, "-" and "_" in its short name, so the dot keeps
/// this one apart from all of them.
const MARKER_WORKFLOW: &str = "sovra.stop-everything";

/// How long a marker run says it may take: a thousand years. Its own time
/// limit is then never among the moments that fall due, so the timer never
/// wakes for it.
const MARKER_KEPT_MS: u64 = 1_000 * 365 * 86_400_000;

pub(super) fn is_marker(workflow: &WorkflowId) -> bool {
    workflow.as_str() == MARKER_WORKFLOW
}

/// Records that `by` stopped everything, and from where: the marker is a run
/// they started. `run` must never have been used.
pub(super) async fn remember_stop(
    store: &dyn WorkflowStore,
    run: RunId,
    owner: u64,
    at: Timestamp,
    by: StoppedBy,
) -> Result<(), WorkflowError> {
    let workflow = WorkflowId::new(MARKER_WORKFLOW);
    let trigger = TriggerEventId::by_hand(run.as_str());
    let mut state = RunState::default();
    let first = state.entry(
        owner,
        at,
        RunEvent::Started {
            run: run.clone(),
            workflow: workflow.clone(),
            definition: DefinitionHash(ContentHash::of(MARKER_WORKFLOW.as_bytes())),
            trigger: trigger.clone(),
            input: BTreeMap::new(),
            started_by: StartedBy::ByHand {
                by: by.who,
                from: by.from,
            },
            run_time_ms: MARKER_KEPT_MS,
            actions: BTreeMap::new(),
            // A marker is a real run in the journal's eyes, never a trial.
            trial: None,
        },
    );
    state.apply(&first)?;
    match store
        .start_run(&workflow, &trigger, &run, first, RunIndex::of(&state))
        .await?
    {
        StartClaim::Started | StartClaim::AlreadyUsed { .. } => Ok(()),
    }
}

/// One stop of everything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EveryStop {
    /// Its name: the marker run it is kept as, or will be once it is written.
    pub(super) stop: RunId,
    /// Who did it, and from where: what each run it stops is told.
    pub(super) by: StoppedBy,
    /// What its marker says could be read. When not, `by` is what is known
    /// without it: only the person this Sovra belongs to can stop everything.
    pub(super) readable: bool,
}

impl EveryStop {
    /// The stop as a screen is told of it.
    pub(super) fn told(&self) -> EverythingStopped {
        EverythingStopped {
            stop: self.stop.clone(),
            by: self.by.who.clone(),
            from: self.readable.then(|| self.by.from.clone()),
        }
    }
}

/// The stop that is in force, when a marker run is among the runs in
/// progress: the newest when there is more than one.
///
/// A marker that cannot be read still counts, and counts as the newest:
/// everything stays stopped, and the person who lets workflows run again is
/// told that this did not work.
pub(super) async fn stop_in_force(
    store: &dyn WorkflowStore,
    in_progress: &[(RunId, WorkflowId)],
) -> Option<EveryStop> {
    let mut newest: Option<(i64, EveryStop)> = None;
    for (run, workflow) in in_progress {
        if !is_marker(workflow) {
            continue;
        }
        let read = store.load(run).await.and_then(|stored| stored.state()).ok();
        let read = read.as_ref().and_then(|state| {
            let by = match state.started_by()? {
                StartedBy::ByHand { by, from } => StoppedBy {
                    who: by.clone(),
                    from: from.clone(),
                },
                StartedBy::AtATime { .. } => return None,
            };
            Some((state.started_at()?.0, by))
        });
        let readable = read.is_some();
        let (at, by) = read.unwrap_or((
            i64::MAX,
            StoppedBy {
                who: Who::Me,
                from: ActedFrom::ThisComputer,
            },
        ));
        let stop = EveryStop {
            stop: run.clone(),
            by,
            readable,
        };
        let is_newer = newest
            .as_ref()
            .is_none_or(|(when, other)| (at, run) > (*when, &other.stop));
        if is_newer {
            newest = Some((at, stop));
        }
    }
    newest.map(|(_, stop)| stop)
}

/// Ends every marker run, so that workflows may run again, and writes into
/// each that `by` let them, and from where: the marker is a run they stopped.
/// Refused, with everything still stopped, when a marker cannot be read or
/// written.
pub(super) async fn forget_stop(
    store: &dyn WorkflowStore,
    owner: u64,
    at: Timestamp,
    by: &StoppedBy,
) -> Result<(), WorkflowError> {
    for (run, workflow) in store.runs_in_progress().await? {
        if !is_marker(&workflow) {
            continue;
        }
        let mut state = store.load(&run).await?.state()?;
        if !state.is_in_progress() {
            continue;
        }
        // A marker written by a newer Sovra is refused by the store here, as
        // any entry from a driver that was replaced is.
        // An earlier attempt may have got as far as this first entry.
        if state.stopped().is_none() {
            let lifted = RunEvent::Stopped {
                by: by.who.clone(),
                from: by.from.clone(),
            };
            let lifted = state.entry(owner, at, lifted);
            state.apply(&lifted)?;
            store.append(&run, lifted, RunIndex::of(&state)).await?;
        }
        let end = match state.stopped().cloned() {
            Some(why) => Outcome::Stopped { why },
            None => Outcome::Done,
        };
        let end = state.entry(owner, at, state.ending(end));
        state.apply(&end)?;
        store.append(&run, end, RunIndex::of(&state)).await?;
    }
    Ok(())
}
