//! Where "stop everything" is remembered, so that it holds after a restart.
//!
//! The store port keeps runs and nothing else: it has no place for a setting.
//! So the driver keeps this one as a run. Stopping everything starts a marker
//! run of a workflow no person can make, and letting workflows run again ends
//! it. While a marker run is in progress, everything is stopped. It is written
//! in one transaction like any start, it is found again by the same query that
//! finds unfinished runs, and nobody ever carries it forward.
//!
//! A marker that can no longer be read cannot be ended either: its journal
//! takes no entry after a damaged one. It keeps everything stopped until a
//! person at this computer says to go on without it. It is then left exactly
//! as it is and a second record names it as put aside, so that no driver
//! counts it again.

use std::collections::{BTreeMap, BTreeSet};

use sovra_core::Timestamp;
use sovra_core::group::ContentHash;
use sovra_core::workflow_runs::EverythingStopped;
use sovra_core::workflows::{
    ActedFrom, DefinitionHash, Outcome, RunEvent, RunId, RunIndex, RunState, StartClaim, StartedBy,
    TriggerEventId, Who, WorkflowError, WorkflowId, WorkflowStore,
};

use super::DriverError;
use super::signals::StoppedBy;

/// The workflow a marker run belongs to. A workflow a person makes can only
/// use small letters, digits, "-" and "_" in its short name, so the dot keeps
/// this one apart from all of them.
const MARKER_WORKFLOW: &str = "sovra.stop-everything";

/// The workflow of the records that say a marker was put aside.
const ASIDE_WORKFLOW: &str = "sovra.stop-put-aside";

/// Starts the run id of such a record. The marker's own run id follows, so
/// what is put aside is known from the list of runs in progress alone, and
/// holds even if this record is damaged one day too.
const ASIDE: &str = "aside-";

/// How long a marker run says it may take: a thousand years. Its own time
/// limit is then never among the moments that fall due, so the timer never
/// wakes for it.
const MARKER_KEPT_MS: u64 = 1_000 * 365 * 86_400_000;

/// Whether a run is one of the driver's own notes and no run at all.
pub(super) fn is_marker(workflow: &WorkflowId) -> bool {
    matches!(workflow.as_str(), MARKER_WORKFLOW | ASIDE_WORKFLOW)
}

/// The markers among the runs in progress that were not put aside.
fn markers(in_progress: &[(RunId, WorkflowId)]) -> Vec<&RunId> {
    let aside: BTreeSet<&str> = in_progress
        .iter()
        .filter(|(_, workflow)| workflow.as_str() == ASIDE_WORKFLOW)
        .filter_map(|(run, _)| run.as_str().strip_prefix(ASIDE))
        .collect();
    in_progress
        .iter()
        .filter(|(_, workflow)| workflow.as_str() == MARKER_WORKFLOW)
        .map(|(run, _)| run)
        .filter(|run| !aside.contains(run.as_str()))
        .collect()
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
    keep_note(store, MARKER_WORKFLOW, run, owner, at, by).await
}

/// Starts the run `run` of `of`, one of the driver's own two workflows. It
/// stays in progress, which is what makes it count. The same note written
/// again changes nothing.
async fn keep_note(
    store: &dyn WorkflowStore,
    of: &str,
    run: RunId,
    owner: u64,
    at: Timestamp,
    by: StoppedBy,
) -> Result<(), WorkflowError> {
    let workflow = WorkflowId::new(of);
    let trigger = TriggerEventId::by_hand(run.as_str());
    let mut state = RunState::default();
    let first = state.entry(
        owner,
        at,
        RunEvent::Started {
            run: run.clone(),
            workflow: workflow.clone(),
            definition: DefinitionHash(ContentHash::of(of.as_bytes())),
            trigger: trigger.clone(),
            input: BTreeMap::new(),
            started_by: StartedBy::ByHand {
                by: by.who,
                from: by.from,
                chat: None,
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
/// everything stays stopped until a person at this computer has it put aside.
pub(super) async fn stop_in_force(
    store: &dyn WorkflowStore,
    in_progress: &[(RunId, WorkflowId)],
) -> Option<EveryStop> {
    let mut newest: Option<(i64, EveryStop)> = None;
    for run in markers(in_progress) {
        let read = store.load(run).await.and_then(|stored| stored.state()).ok();
        let read = read.as_ref().and_then(|state| {
            let by = match state.started_by()? {
                StartedBy::ByHand { by, from, .. } => StoppedBy {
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

/// What to do about a marker that cannot be read, when workflows are let run
/// again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Damaged {
    /// Say so, and leave everything as it is.
    Say,
    /// The person was told, and chose to go on without it.
    PutAside,
}

/// Ends every marker run, so that workflows may run again, and writes into
/// each that `by` let them, and from where: the marker is a run they stopped.
///
/// Refused, with everything still stopped and nothing written, when a marker
/// cannot be read and `damaged` does not say to put it aside, or when that is
/// asked from anywhere but this computer. A failure half-way leaves everything
/// stopped too, and asking again finishes the job: what is put aside goes
/// first, and any other marker still counts until it is ended.
pub(super) async fn forget_stop(
    store: &dyn WorkflowStore,
    owner: u64,
    at: Timestamp,
    by: &StoppedBy,
    damaged: Damaged,
) -> Result<(), DriverError> {
    let in_progress = store.runs_in_progress().await?;
    let mut readable = Vec::new();
    let mut unreadable = Vec::new();
    for run in markers(&in_progress) {
        match store.load(run).await.and_then(|stored| stored.state()) {
            Ok(state) => readable.push((run, state)),
            // The store itself is not there: nothing is known of the marker.
            Err(error @ WorkflowError::Unavailable(_)) => return Err(error.into()),
            // A store says the same of an entry it cannot make sense of as of
            // a read that failed. Taking the second for the first does no
            // harm: a person is asked, and the marker is not touched.
            Err(error) => {
                tracing::warn!(%run, %error, "what was kept of a stop of everything cannot be read");
                unreadable.push(run);
            }
        }
    }
    if !unreadable.is_empty() {
        if by.from != ActedFrom::ThisComputer {
            return Err(DriverError::LiftedOnlyHere);
        }
        if damaged == Damaged::Say {
            return Err(DriverError::StopNotReadable);
        }
    }
    for run in unreadable {
        let note = RunId::new(format!("{ASIDE}{run}"));
        keep_note(store, ASIDE_WORKFLOW, note, owner, at, by.clone()).await?;
        tracing::warn!(%run, "what was kept of a stop of everything was put aside as it is");
    }
    for (run, mut state) in readable {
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
            store.append(run, lifted, RunIndex::of(&state)).await?;
        }
        let end = match state.stopped().cloned() {
            Some(why) => Outcome::Stopped { why },
            None => Outcome::Done,
        };
        let end = state.entry(owner, at, state.ending(end));
        state.apply(&end)?;
        store.append(run, end, RunIndex::of(&state)).await?;
    }
    Ok(())
}
