//! The runs that lines in chats are about. The screens are told how each of
//! them stands, whatever else they show, until it has ended: a line that said
//! "Started" for good would be wrong soon.

use std::collections::{BTreeMap, BTreeSet};

use futures::{StreamExt as _, stream};
use sovra_core::workflow_runs::{RunRow, WorkflowEvent};
use sovra_core::workflows::{RunId, RunSummary, WorkflowError};

use super::{Marked, READ_AT_ONCE, ROWS_WAIT, Reads, say_as_the_run};
use crate::workflows::{DriverError, RunSnapshot};

/// How many runs are followed at once. Far more than anybody starts by name
/// and leaves unfinished.
const MAX_FOLLOWED: usize = 256;

/// Each run that is followed, as it was last told.
#[derive(Default)]
pub(super) struct Followed(BTreeMap<RunId, Option<RunRow>>);

impl Followed {
    /// Follows `runs` too, and gives back those that are to be told of now.
    pub(super) fn add(&mut self, runs: Vec<RunId>) -> BTreeSet<RunId> {
        let mut added = BTreeSet::new();
        for run in runs {
            if self.0.len() >= MAX_FOLLOWED && !self.0.contains_key(&run) {
                tracing::warn!(%run, "too many runs are followed for one more");
                continue;
            }
            // Whoever asks is told, also when it was told of before.
            self.0.insert(run.clone(), None);
            added.insert(run);
        }
        added
    }

    /// The same runs, with nothing told of any yet: the screens forgot what
    /// they were told.
    pub(super) fn untold(&self) -> Self {
        Self(self.0.keys().map(|run| (run.clone(), None)).collect())
    }

    /// The runs `marked` is about.
    pub(super) fn among(&self, marked: &Marked) -> Vec<RunId> {
        let runs = self.0.keys().filter(|run| {
            marked.everything || marked.runs.contains(*run) || marked.lines.contains(*run)
        });
        runs.cloned().collect()
    }

    /// What is new about `runs`, when anything is, and those that could not be
    /// read or not soon. One that has ended is not followed any more.
    pub(super) async fn news(
        &mut self,
        reads: &Reads<'_>,
        runs: Vec<RunId>,
    ) -> (Option<WorkflowEvent>, BTreeSet<RunId>) {
        let mut unread: BTreeSet<RunId> = runs.iter().cloned().collect();
        let (mut rows, mut gone) = (Vec::new(), Vec::new());
        let mut coming = stream::iter(runs)
            .map(|run| async move {
                let read = reads.run(&run).await;
                (run, read)
            })
            .buffer_unordered(READ_AT_ONCE);
        let until = tokio::time::Instant::now() + ROWS_WAIT;
        while let Ok(Some((run, read))) = tokio::time::timeout_at(until, coming.next()).await {
            match read {
                Ok(snapshot) => {
                    unread.remove(&run);
                    let row = row_of(&run, &snapshot);
                    let told = if row.in_progress {
                        self.0.insert(run, Some(row.clone())).flatten()
                    } else {
                        self.0.remove(&run).flatten()
                    };
                    if told.as_ref() != Some(&row) {
                        rows.push(row);
                    }
                }
                Err(DriverError::Workflow(WorkflowError::NotFound(_))) => {
                    unread.remove(&run);
                    self.0.remove(&run);
                    gone.push(run);
                }
                Err(error) => {
                    tracing::debug!(%run, %error, "a run a chat has a line about could not be read");
                }
            }
        }
        let news = !rows.is_empty() || !gone.is_empty();
        (
            news.then_some(WorkflowEvent::Followed { rows, gone }),
            unread,
        )
    }
}

fn row_of(run: &RunId, snapshot: &RunSnapshot) -> RunRow {
    let state = &snapshot.state;
    let mut row = RunRow {
        run: run.clone(),
        status: String::new(),
        started_by: state.started_by().cloned(),
        started_at: state.started_at(),
        ended_at: None,
        in_progress: false,
        trial: snapshot.trial,
        waiting_its_turn: false,
        needs_you: false,
    };
    say_as_the_run(&mut row, snapshot);
    if row.ended_at.is_some() {
        // As a list of runs has it: what a step said can be very long.
        row.status = RunSummary::of(state).words();
    }
    row
}
