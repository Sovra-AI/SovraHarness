//! Writing a conversation while its agent works. A save is put together and written
//! away from the actor, so a slow disk never holds up Allow or Stop, and saves of one
//! conversation are numbered, so an older one never replaces a newer one.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use sovra_core::code::{CodeEvent, CodeSessionSummary};

use super::{Events, store::Store, turn::Shared};

/// The least time between two saves of one working agent once something worth saving
/// happened, and while it only writes text. Whatever the last save took, ten times that
/// passes before the next, so a long conversation on a slow disk is not always saving.
pub(super) const SOON: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 5_000 });
pub(super) const LATER: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 15_000 });
/// How often the actor looks for a save that is due.
pub(super) const LOOK: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 1_000 });

pub(super) fn gap(soon: bool, last_took: Duration) -> Duration {
    if soon { SOON } else { LATER }.max(last_took * 10)
}

/// What counts as the last save's time after it failed: what it took, and at least
/// twice as long as the time before, so a save that keeps failing (a conversation over
/// its size limit, a full disk) is put together less and less often. Capped, so a
/// freed disk is used again within minutes.
pub(super) fn failed(last_took: Duration, elapsed: Duration) -> Duration {
    const MOST: Duration = Duration::from_secs(60);
    let backed_off = last_took.saturating_mul(2).max(SOON / 10).min(MOST);
    elapsed.max(backed_off)
}

/// The order of one conversation's saves.
#[derive(Debug, Clone, Default)]
pub(super) struct Order {
    next: Arc<AtomicU64>,
    /// The number of the newest save written. Held while one is being written, also
    /// when whoever asked for it has gone.
    last: Arc<tokio::sync::Mutex<u64>>,
}

/// Where a save takes the model's own history from.
pub(super) enum History {
    /// From the helper, which must not be in a turn.
    Helper(Box<sovra_adk::CodeHelper>),
    /// As it was before the turn that runs now: a helper can't be read during one.
    Kept(Option<Arc<sovra_adk::CodeHistory>>),
}

/// One save. Everything that takes time is in [`Self::write`].
pub(super) struct Save {
    number: u64,
    order: Order,
    store: Store,
    session: CodeSessionSummary,
    events: Events,
    shared: Arc<Shared>,
    serial: Arc<AtomicU64>,
    history: History,
    /// Saved as if this had been told already.
    pub(super) ending: Option<CodeEvent>,
}

impl Save {
    pub(super) fn new(
        order: &Order,
        store: Store,
        session: CodeSessionSummary,
        events: Events,
        shared: Arc<Shared>,
        serial: Arc<AtomicU64>,
        history: History,
    ) -> Self {
        Self {
            number: order.next.fetch_add(1, Ordering::Relaxed) + 1,
            order: order.clone(),
            store,
            session,
            events,
            shared,
            serial,
            history,
            ending: None,
        }
    }

    /// Writes it, and says how long that took, whether it worked or not.
    pub(super) async fn write_timed(self) -> (Result<Duration, String>, Duration) {
        let began = Instant::now();
        let written = self.write().await;
        (written, began.elapsed())
    }

    /// Writes it, unless a newer one has been written. Returns how long that took.
    pub(super) async fn write(self) -> Result<Duration, String> {
        let history = match self.history {
            History::Helper(helper) => Some(Arc::new(helper.history().await?)),
            History::Kept(history) => history,
        };
        let mut last = Arc::clone(&self.order.last).lock_owned().await;
        if *last > self.number {
            return Ok(Duration::ZERO);
        }
        tokio::task::spawn_blocking(move || {
            let began = Instant::now();
            let transcript = self
                .events
                .transcript(&self.session.id, self.ending.as_ref());
            let mut saved = self
                .shared
                .saved(history.map(Arc::unwrap_or_clone), transcript);
            saved.next_call = self.serial.load(Ordering::Relaxed);
            self.store.write_conversation(&self.session, &saved)?;
            *last = self.number;
            Ok(began.elapsed())
        })
        .await
        .map_err(|_| "Saving the Code conversation stopped unexpectedly.")?
    }
}

#[cfg(test)]
#[path = "saving_tests.rs"]
mod tests;
