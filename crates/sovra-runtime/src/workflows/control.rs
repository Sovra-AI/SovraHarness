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

/// Who stopped everything and from where, when a marker run is among the runs
/// in progress.
///
/// A marker that cannot be read still counts: everything stays stopped, and
/// the person who lets workflows run again is told why that did not work.
pub(super) async fn stopped_by(
    store: &dyn WorkflowStore,
    in_progress: &[(RunId, WorkflowId)],
) -> Option<StoppedBy> {
    // What is said of a marker nobody can read.
    let by_me = || StoppedBy {
        who: Who::Me,
        from: ActedFrom::ThisComputer,
    };
    let mut stopped = None;
    for (run, workflow) in in_progress {
        if !is_marker(workflow) {
            continue;
        }
        let by = match store.load(run).await.and_then(|stored| stored.state()) {
            Ok(state) => match state.started_by() {
                Some(StartedBy::ByHand { by, from }) => StoppedBy {
                    who: by.clone(),
                    from: from.clone(),
                },
                Some(StartedBy::AtATime { .. }) | None => by_me(),
            },
            Err(_) => by_me(),
        };
        stopped.get_or_insert(by);
    }
    stopped
}

/// Ends every marker run, so that workflows may run again. Refused, with
/// everything still stopped, when a marker cannot be read or written.
pub(super) async fn forget_stop(
    store: &dyn WorkflowStore,
    owner: u64,
    at: Timestamp,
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
        let end = state.entry(owner, at, state.ending(Outcome::Done));
        state.apply(&end)?;
        store.append(&run, end, RunIndex::of(&state)).await?;
    }
    Ok(())
}
