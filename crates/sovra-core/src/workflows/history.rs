//! How much of a workflow's history is kept, and which of it goes.
//!
//! A run is kept after it has ended, so that a person can look back at what it
//! did. Nothing else would ever end that: a workflow that starts every few
//! minutes adds a run each time, for as long as Sovra is on this computer. So
//! each workflow's runs are kept up to a number, and beyond it the ones that
//! started first go. This is the whole rule. A driver carries it out through
//! [`WorkflowStore::forget_run`](super::WorkflowStore::forget_run).

use super::run::RunId;
use super::store::EndedRun;
use crate::Timestamp;

/// The most runs of one workflow that are kept, tries included.
///
/// One that starts every ten minutes keeps a week, and one that starts once a
/// day nearly three years.
pub const MAX_RUNS_KEPT: u64 = 1_000;

/// Which runs of a workflow go, so that no more than `most` of its `kept` runs
/// are kept.
///
/// `ended` are runs of it that are over, the ones that started first at the
/// front ([`WorkflowStore::ended_runs`](super::WorkflowStore::ended_runs)). It
/// may be the first part of them: whoever asks counts again and asks again
/// until nothing is named. A run in progress is never among them, so it is
/// never named, and a workflow all of whose runs are going keeps them all.
///
/// A run that started at or after `today` stays, however many there are. What
/// a workflow may do in one day is counted from the runs that are kept
/// ([`WorkflowStore::runs_started_since`](super::WorkflowStore::runs_started_since)),
/// so one that was let go of today would let another start in its place.
pub fn runs_to_forget(kept: u64, most: u64, ended: &[EndedRun], today: Timestamp) -> Vec<RunId> {
    let too_many = usize::try_from(kept.saturating_sub(most)).unwrap_or(usize::MAX);
    ended
        .iter()
        // When a run started can be lost only with its first entry. No list
        // shows such a run and no count for a day holds it.
        .filter(|run| run.started_at.is_none_or(|at| at < today))
        .take(too_many)
        .map(|run| run.run.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs that started at these moments, in this order.
    fn ended<const N: usize>(at: [Option<i64>; N]) -> Vec<EndedRun> {
        at.into_iter()
            .enumerate()
            .map(|(place, at)| EndedRun {
                run: RunId::new(format!("run-{place}")),
                started_at: at.map(Timestamp),
            })
            .collect()
    }

    fn named(runs: &[RunId]) -> Vec<&str> {
        runs.iter().map(RunId::as_str).collect()
    }

    #[test]
    fn only_the_first_runs_beyond_the_limit_go() {
        let over = ended([Some(1), Some(2), Some(3), Some(4)]);
        let today = Timestamp(100);
        // At the limit and below it everything stays.
        assert_eq!(runs_to_forget(4, 4, &over, today), []);
        assert_eq!(runs_to_forget(0, 4, &[], today), []);
        // Beyond it, as many go as are too many, from the front.
        assert_eq!(named(&runs_to_forget(5, 4, &over, today)), ["run-0"]);
        assert_eq!(
            named(&runs_to_forget(7, 4, &over, today)),
            ["run-0", "run-1", "run-2"]
        );
        // Runs in progress count, and cannot be named: they are not handed
        // over. Every run that is over goes then, and no more is asked for.
        assert_eq!(runs_to_forget(1_000, 4, &over, today).len(), 4);
        assert_eq!(runs_to_forget(u64::MAX, 0, &over, today).len(), 4);
    }

    #[test]
    fn a_run_that_started_today_stays_however_many_there_are() {
        let over = ended([None, Some(98), Some(99), Some(100), Some(101)]);
        // The day began at 100.
        assert_eq!(
            named(&runs_to_forget(50, 1, &over, Timestamp(100))),
            ["run-0", "run-1", "run-2"]
        );
        // A clock that was set back puts runs ahead of now. They stay too.
        assert_eq!(
            named(&runs_to_forget(50, 1, &over, Timestamp(0))),
            ["run-0"]
        );
    }
}
