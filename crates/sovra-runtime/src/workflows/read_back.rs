//! Reading runs back for whoever shows them.
//!
//! A run is shown while it goes on, and each entry it writes is a reason to
//! read it again. Its journal only ever grows, so of a run in progress what
//! its entries add up to is kept here, and the next read takes in only the
//! entries that are new. Without that, showing a run of two hundred steps
//! would mean reading four hundred entries several times a second.
//!
//! What is kept was read from the store like any other. It is never the state
//! of the task that carries the run: that one is ahead of the store while an
//! entry is being written, and nothing is shown before it is saved.
//!
//! Nothing here decides whether a run goes on. The task that takes a run up
//! reads its whole journal and holds every entry to the one before it.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use sovra_core::workflows::{RunId, RunState, WorkflowError, WorkflowStore, fold};

/// How many runs in progress are kept. What a run holds can be large, and
/// few are shown at once: another is read whole, which is right too.
const KEPT: usize = 4;

/// The runs in progress that were read last, the latest at the back.
#[derive(Default)]
pub(super) struct ReadBack {
    kept: Mutex<VecDeque<(RunId, Arc<RunState>)>>,
}

impl ReadBack {
    /// What the journal of `run` adds up to now, and why it cannot be trusted
    /// when it cannot: then it is what the entries that can be read add up to.
    pub(super) async fn run(
        &self,
        store: &dyn WorkflowStore,
        run: &RunId,
    ) -> Result<(Arc<RunState>, Option<WorkflowError>), WorkflowError> {
        // It is taken out while it is read on, so whoever reads the same run
        // at the same moment reads it whole.
        if let Some(mut state) = self.take(run) {
            let more = store.load_from(run, state.position()).await?;
            if Arc::make_mut(&mut state)
                .read_on(&more.entries, &more.head)
                .is_ok()
            {
                self.keep(run, &state);
                return Ok((state, None));
            }
            // The journal does not carry on from what was read before. What
            // is wrong with it, reading it whole says.
        }
        let stored = store.load(run).await?;
        match stored.state() {
            Ok(state) => {
                let state = Arc::new(state);
                self.keep(run, &state);
                Ok((state, None))
            }
            Err(damage) => Ok((Arc::new(fold(&stored.entries)), Some(damage))),
        }
    }

    fn take(&self, run: &RunId) -> Option<Arc<RunState>> {
        let mut kept = self.kept();
        let place = kept.iter().position(|(kept, _)| kept == run)?;
        kept.remove(place).map(|(_, state)| state)
    }

    /// A run that is over does not grow any more, so it is not kept.
    fn keep(&self, run: &RunId, state: &Arc<RunState>) {
        if !state.is_in_progress() {
            return;
        }
        let mut kept = self.kept();
        kept.retain(|(kept, _)| kept != run);
        while kept.len() >= KEPT {
            kept.pop_front();
        }
        kept.push_back((run.clone(), Arc::clone(state)));
    }

    fn kept(&self) -> MutexGuard<'_, VecDeque<(RunId, Arc<RunState>)>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
