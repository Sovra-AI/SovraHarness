//! The working copies trial runs are run on.
//!
//! **Try it** runs the copy of a workflow the person is looking at, which
//! need not be a kept version: where kept versions come from may never have
//! heard of it. So a trial is handed its copy when it starts, and the driver
//! keeps that copy here for as long as the trial goes, and a little longer,
//! so that a trial that has just ended can still be read back step by step.
//!
//! It is kept in memory and nowhere else. A trial that is found unfinished
//! after a restart, and whose copy is neither here nor among the kept
//! versions, is ended in plain words.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use sovra_core::workflows::{Definition, DefinitionHash, RunId, WorkflowId};

/// How many copies are kept after the last trial run on them has ended. A
/// copy with a trial still going is never dropped.
const KEPT_AFTER: usize = 16;

struct Copy {
    definition: Arc<Definition>,
    /// The trials still going on this copy.
    going: BTreeSet<RunId>,
    /// When its last trial ended, by a counter: the lowest is dropped first.
    idle_since: u64,
}

#[derive(Default)]
struct Kept {
    copies: BTreeMap<(WorkflowId, DefinitionHash), Copy>,
    clock: u64,
}

/// Working copies by workflow and hash. A copy is named by the hash of what
/// it says, so two trials of the same copy share one.
#[derive(Default)]
pub(super) struct TrialCopies {
    kept: Mutex<Kept>,
}

impl TrialCopies {
    /// Keeps `definition` for the trial `run`.
    pub(super) fn keep(&self, run: &RunId, definition: &Arc<Definition>) {
        let key = (definition.id.clone(), definition.hash());
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.copies
            .entry(key)
            .or_insert_with(|| Copy {
                definition: Arc::clone(definition),
                going: BTreeSet::new(),
                idle_since: 0,
            })
            .going
            .insert(run.clone());
    }

    pub(super) fn get(
        &self,
        workflow: &WorkflowId,
        hash: DefinitionHash,
    ) -> Option<Arc<Definition>> {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.copies
            .get(&(workflow.clone(), hash))
            .map(|copy| Arc::clone(&copy.definition))
    }

    /// The trial `run` is over. Its copy stays a while for reading the trial
    /// back, and the copies nobody has tried for longest make room.
    pub(super) fn ended(&self, run: &RunId, workflow: &WorkflowId, hash: DefinitionHash) {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.clock += 1;
        let now = kept.clock;
        if let Some(copy) = kept.copies.get_mut(&(workflow.clone(), hash)) {
            copy.going.remove(run);
            copy.idle_since = now;
        }
        let mut idle: Vec<(u64, (WorkflowId, DefinitionHash))> = kept
            .copies
            .iter()
            .filter(|(_, copy)| copy.going.is_empty())
            .map(|(key, copy)| (copy.idle_since, key.clone()))
            .collect();
        idle.sort();
        let too_many = idle.len().saturating_sub(KEPT_AFTER);
        for (_, key) in idle.into_iter().take(too_many) {
            kept.copies.remove(&key);
        }
    }
}
