//! The one timer of the whole driver.
//!
//! A run that waits for a time holds no task. Its store row says when it must
//! be looked at again, and this loop sleeps until the earliest such moment of
//! any run, then names the runs that are due. It never reads a journal.
//!
//! The store is asked only for what falls due before the next look, so a
//! thousand runs waiting for next week cost one small query a minute.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use sovra_core::Timestamp;
use sovra_core::workflows::{RunId, WorkflowStore};
use tokio::sync::{Notify, mpsc};

use super::{DriverSettings, WorkflowClock};

#[derive(Default)]
struct Plan {
    /// When the timer means to look at the store next. `None` while it is
    /// looking, when any moment a run names is news to it.
    next_look: Option<Timestamp>,
    /// Look at the store now, whatever the plan was.
    look: bool,
}

/// How the rest of the driver tells the timer that something changed.
#[derive(Default)]
pub(super) struct TimerBell {
    plan: Mutex<Plan>,
    rung: Notify,
}

impl TimerBell {
    /// A run now waits for `due`. The timer wakes for it only if it would
    /// otherwise have slept past it.
    pub(super) fn waits_for(&self, due: Timestamp) {
        let mut plan = self.plan.lock().unwrap_or_else(PoisonError::into_inner);
        if plan.next_look.is_none_or(|planned| due < planned) {
            plan.next_look = Some(due);
            drop(plan);
            self.rung.notify_one();
        }
    }

    /// Look at the store now: the clock moved, or a caller asked.
    pub(super) fn look_now(&self) {
        self.plan
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .look = true;
        self.rung.notify_one();
    }

    /// The timer is about to read the store. What it is told from here on is
    /// not in the answer it reads, so it is kept.
    fn looking(&self) {
        *self.plan.lock().unwrap_or_else(PoisonError::into_inner) = Plan::default();
    }

    /// The timer means to look again at `at`. Gives back the moment to wake
    /// at: `at`, or earlier if a run named an earlier moment during the read.
    fn sleep_until(&self, at: Timestamp) -> Timestamp {
        let mut plan = self.plan.lock().unwrap_or_else(PoisonError::into_inner);
        let wake = plan.next_look.map_or(at, |told| told.min(at));
        plan.next_look = Some(wake);
        wake
    }

    /// Whether to look now, and otherwise when.
    fn read(&self) -> (bool, Option<Timestamp>) {
        let plan = self.plan.lock().unwrap_or_else(PoisonError::into_inner);
        (plan.look, plan.next_look)
    }
}

/// `to - from` as a sleep, never negative.
fn until(from: Timestamp, to: Timestamp) -> Duration {
    Duration::from_millis(u64::try_from(to.0.saturating_sub(from.0)).unwrap_or(0))
}

/// The least the timer sleeps between two looks at the store.
const SHORTEST_NAP: Duration = Duration::from_millis(10);

fn after(at: Timestamp, nap: Duration) -> Timestamp {
    Timestamp(at.0.saturating_add(i64::try_from(nap.as_millis()).unwrap_or(i64::MAX)))
}

/// Sleeps until the earliest moment any run waits for, then sends the runs
/// that are due down `due`. Ends when the driver that reads `due` has gone.
pub(super) async fn keep_time(
    store: Arc<dyn WorkflowStore>,
    clock: WorkflowClock,
    settings: DriverSettings,
    bell: Arc<TimerBell>,
    due: mpsc::Sender<Vec<RunId>>,
) {
    loop {
        let now = clock.now();
        bell.looking();
        // Everything due before the next look at the latest: what is due
        // now, and what will come due while the timer sleeps.
        let nap = match store.due_timers(after(now, settings.longest_nap)).await {
            Ok(rows) => {
                let runs: BTreeSet<RunId> = rows
                    .iter()
                    .filter(|row| row.due_at <= now)
                    .map(|row| row.run.clone())
                    .collect();
                let coming = rows
                    .iter()
                    .filter(|row| row.due_at > now)
                    .map(|row| row.due_at)
                    .min();
                tracing::debug!(due = runs.len(), rows = rows.len(), "workflow timer looked");
                let any_due = !runs.is_empty();
                if any_due && due.send(runs.into_iter().collect()).await.is_err() {
                    return;
                }
                let next = coming.map_or(settings.longest_nap, |at| until(now, at));
                if any_due {
                    // A due run that moves on says so through the bell. One
                    // that cannot move must not be asked about in a spin.
                    next.min(settings.retry_nap)
                } else {
                    next.min(settings.longest_nap)
                }
            }
            Err(error) => {
                tracing::warn!(%error, "workflow timer could not read what is due");
                settings.retry_nap
            }
        };
        // Never a busy loop, whatever the settings say.
        let planned = bell.sleep_until(after(now, nap.max(SHORTEST_NAP)));
        let mut wake = tokio::time::Instant::now() + until(clock.now(), planned);
        loop {
            tokio::select! {
                () = tokio::time::sleep_until(wake) => break,
                () = bell.rung.notified() => {
                    let (look, next_look) = bell.read();
                    if look {
                        break;
                    }
                    if let Some(sooner) = next_look {
                        let at = tokio::time::Instant::now() + until(clock.now(), sooner);
                        wake = wake.min(at);
                    }
                }
                () = due.closed() => return,
            }
        }
    }
}
