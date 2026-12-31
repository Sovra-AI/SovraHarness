//! Starts the workflows that are on at their set times.
//!
//! One loop for all of them. The core says when each is due
//! ([`Timetable`]); this file waits for it, saves, and asks the service for
//! the start, which goes the same way as a press of **Run**.
//!
//! - **It sleeps until the next time**, and never longer than a minute. No
//!   computer says that it slept, that its clock was set or that its zone
//!   changed, so it looks. Turning a workflow on or off wakes it at once.
//! - **Saved, then started, then saved.** The time is written down before its
//!   run is asked for. A Sovra that is closed in between asks for the same
//!   time again, and the store says whether it had its run.
//! - **A few at a time**, the one that was due first before the others. After
//!   two weeks closed many workflows are due at the same moment.
//! - **It tells the screens when each starts next**, and changes nothing that
//!   a person is looking at.
//!
//! A workflow whose record cannot be read or saved just now does not start:
//! it is tried again a little later, as the same time.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_channel::Sender;
use sovra_core::workflow_runs::{NotRunRow, SetTimeRow, WorkflowEvent};
use sovra_core::workflows::{
    ClockIs, ClockWatch, HeldTimes, HeldUp, NextStart, SetTime, TIMETABLE_RECORD, Timetable,
    TurnWent, WhyNotStarted, WorkflowId, look,
};
use sovra_core::{Event, LocalZone, MemoryStore, Timestamp};
use tokio::sync::{oneshot, watch};
use tokio::time::Instant;

use super::Parts;
use super::reader::Message;
use crate::workflow_desk::DeskReader;
use crate::workflows::{DriverSettings, WorkflowClock};

/// The least it sleeps, so that nothing makes it spin.
const SHORTEST_NAP: Duration = Duration::from_millis(5);

/// How often a start that cannot be made for a reason that may pass is asked
/// for before it is written down as one that did not happen.
const TRIES: u32 = 3;

// ---------------------------------------------------------------------------
// What is saved
// ---------------------------------------------------------------------------

/// Where the timetables are kept: beside the desk's own records.
#[derive(Clone)]
pub(crate) enum SavedTimes {
    Store(Arc<dyn MemoryStore>),
    /// No storage was given: kept for this run, as the workflows are.
    Session(Arc<Mutex<BTreeMap<WorkflowId, String>>>),
}

impl SavedTimes {
    pub(crate) fn new(store: Option<Arc<dyn MemoryStore>>) -> Self {
        store.map_or_else(|| Self::Session(Arc::default()), Self::Store)
    }

    async fn json(&self, id: &WorkflowId) -> Result<Option<String>, String> {
        match self {
            Self::Store(store) => store
                .record(TIMETABLE_RECORD, id.as_str())
                .await
                .map_err(|error| error.to_string()),
            Self::Session(kept) => Ok(kept
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(id)
                .cloned()),
        }
    }

    async fn read(&self, id: &WorkflowId) -> Result<Option<Timetable>, String> {
        Ok(self.json(id).await?.map(|json| Timetable::from_json(&json)))
    }

    /// Saves a timetable. It is left at the revision it was read at when that
    /// fails, so that it can be saved again.
    async fn write(&self, id: &WorkflowId, table: &mut Timetable) -> Result<(), String> {
        let mut next = table.clone();
        let row = next.row(id)?;
        match self {
            Self::Session(kept) => {
                kept.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(id.clone(), row.record_json);
            }
            Self::Store(store) => {
                if let Err(error) = store
                    .save_record(&row, row.revision.saturating_sub(1))
                    .await
                {
                    // The write may have landed and only its answer been lost.
                    match store.record(TIMETABLE_RECORD, id.as_str()).await {
                        Ok(Some(saved)) if saved == row.record_json => {}
                        Ok(_) | Err(_) => return Err(error.to_string()),
                    }
                }
            }
        }
        *table = next;
        Ok(())
    }

    /// The starts of a workflow that did not happen at their time, the newest
    /// first.
    pub(super) async fn not_started(
        &self,
        id: &WorkflowId,
        zone: &LocalZone,
        now: Timestamp,
    ) -> Vec<NotRunRow> {
        let table = match self.read(id).await {
            Ok(table) => table.unwrap_or_default(),
            Err(error) => {
                tracing::warn!(workflow = %id, %error, "the starts that did not happen could not be read");
                return Vec::new();
            }
        };
        table
            .not_started()
            .iter()
            .rev()
            .map(|not| NotRunRow {
                at: not.due_at,
                why: not.why_words(zone, now),
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Asking for a start
// ---------------------------------------------------------------------------

/// One time that has come, as the service is asked to start its run.
#[derive(Debug, Clone)]
pub(super) struct DueStart {
    pub(super) workflow: WorkflowId,
    /// The turning on it was planned for. Another one has a plan of its own.
    pub(super) since: Timestamp,
    /// The time, which names the event the run is claimed under.
    pub(super) due_at: Timestamp,
    /// What kept Sovra from starting it then.
    pub(super) held: Option<HeldUp>,
}

/// What came of asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DueWent {
    /// It is dealt with, whether or not a run started.
    Went(TurnWent),
    /// The person has turned the workflow on anew since it was planned.
    TurnedAgain,
    /// Nothing could be decided just now. It is asked for again as the same
    /// time: without end while there is no reason given, and otherwise a few
    /// times, after which that is why it did not start.
    NotNow { in_the_end: Option<WhyNotStarted> },
}

// ---------------------------------------------------------------------------
// The loop
// ---------------------------------------------------------------------------

fn time_between(now: Timestamp, then: Timestamp) -> Duration {
    Duration::from_millis(u64::try_from(then.0.saturating_sub(now.0)).unwrap_or(0))
}

/// One workflow that is on and starts at a set time.
struct Kept {
    on: SetTime,
    table: Timetable,
    /// `table` is not what is saved.
    unsaved: bool,
    /// How often its start could not be decided, and when to ask again.
    tries: u32,
    ask_again: Option<Instant>,
}

/// Which workflows have to be read from the desk again.
enum Unread {
    Everything,
    These(BTreeSet<WorkflowId>),
}

impl Unread {
    fn is_nothing(&self) -> bool {
        matches!(self, Self::These(these) if these.is_empty())
    }

    fn also(&mut self, more: BTreeSet<WorkflowId>) {
        match self {
            Self::Everything => {}
            Self::These(these) => these.extend(more),
        }
    }
}

pub(super) struct SetTimes {
    desk: DeskReader,
    saved: SavedTimes,
    clock: WorkflowClock,
    /// When this Sovra was open and nothing could start.
    held: Arc<HeldTimes>,
    settings: DriverSettings,
    events: Sender<Event>,
    /// The service that starts runs.
    service: Sender<Message>,
    kept: BTreeMap<WorkflowId, Kept>,
    unread: Unread,
    /// What the screens were last told.
    told: Option<BTreeMap<WorkflowId, SetTimeRow>>,
    /// The same, for whoever asks the service without a screen.
    known: watch::Sender<BTreeMap<WorkflowId, SetTimeRow>>,
}

impl SetTimes {
    pub(super) fn new(
        parts: &Parts,
        settings: DriverSettings,
        service: Sender<Message>,
        known: watch::Sender<BTreeMap<WorkflowId, SetTimeRow>>,
    ) -> Self {
        Self {
            desk: parts.desk.clone(),
            saved: parts.times.clone(),
            clock: parts.clock.clone(),
            held: Arc::clone(&parts.held),
            settings,
            events: parts.events.clone(),
            service,
            kept: BTreeMap::new(),
            unread: Unread::Everything,
            told: None,
            known,
        }
    }

    /// Runs until whoever owns the task ends it. That is safe at any point:
    /// what is not saved yet is worked out again, and a time that has its run
    /// is not given another.
    pub(super) async fn keep(mut self) {
        let began = Instant::now();
        let mut watch = ClockWatch::new(self.settings.clock_settles);
        loop {
            let mut nap = self.read_the_desk().await;
            let (now, zone) = (self.clock.now(), self.clock.zone());
            nap = nap.min(match watch.look(now, began.elapsed()) {
                ClockIs::NotSet => {
                    tracing::debug!("the clock is not set; no workflow starts by it");
                    self.settings.clock_settles
                }
                ClockIs::Settling { look_again } => {
                    self.tell(&zone, now).await;
                    look_again
                }
                ClockIs::Even => self.start_what_is_due(&zone).await,
            });
            tokio::select! {
                () = tokio::time::sleep(nap.max(SHORTEST_NAP)) => {}
                turned = self.desk.turned_on_or_off() => self.unread.also(turned),
            }
        }
    }

    /// Reads what was turned on or off since the last time. Says how soon to
    /// look again: what could not be read is still to be.
    async fn read_the_desk(&mut self) -> Duration {
        let mut nap = self.settings.longest_nap;
        if self.unread.is_nothing() {
            return nap;
        }
        let on = match self.desk.which_are_on().await {
            Ok(on) => on,
            Err(error) => {
                tracing::warn!(%error, "which workflows are on could not be read; trying again");
                return nap.min(self.settings.retry_nap);
            }
        };
        let unread = std::mem::replace(&mut self.unread, Unread::These(BTreeSet::new()));
        let read = match unread {
            Unread::Everything => on.clone(),
            Unread::These(these) => these,
        };
        self.kept.retain(|id, _| on.contains(id));
        let mut again = BTreeSet::new();
        for id in read {
            let done = if on.contains(&id) {
                self.read_one(&id).await
            } else {
                self.is_off(&id).await
            };
            match done {
                Ok(true) => {}
                Ok(false) => {
                    again.insert(id);
                }
                Err(error) => {
                    tracing::warn!(workflow = %id, %error, "when a workflow starts could not be read; trying again");
                    nap = nap.min(self.settings.retry_nap);
                    again.insert(id);
                }
            }
        }
        self.unread.also(again);
        nap
    }

    /// Takes up a workflow that is on. False when nothing is known of when it
    /// starts, which may be so for good: that is no reason to look often.
    async fn read_one(&mut self, id: &WorkflowId) -> Result<bool, String> {
        // It is on. When what was turned on cannot be read its plan stands, so
        // that its next time says why nothing started.
        let on = match self.desk.standing(id).await {
            Ok(standing) => {
                let on = standing.set_time();
                if on.is_none() {
                    // It starts by hand.
                    self.kept.remove(id);
                    return Ok(true);
                }
                on
            }
            Err(_) => None,
        };
        let (table, unsaved) = match self.kept.remove(id) {
            Some(kept) => (kept.table, kept.unsaved),
            None => (self.saved.read(id).await?.unwrap_or_default(), false),
        };
        let Some(on) = on.or_else(|| table.on()) else {
            tracing::debug!(workflow = %id, "a workflow is on with no version that can be read");
            return Ok(false);
        };
        self.kept.insert(
            id.clone(),
            Kept {
                on,
                table,
                unsaved,
                tries: 0,
                ask_again: None,
            },
        );
        Ok(true)
    }

    /// A workflow is off. Nothing is written for that: turning it on again is
    /// another plan. Of one that was deleted nothing is kept.
    async fn is_off(&self, id: &WorkflowId) -> Result<bool, String> {
        let this = BTreeSet::from([id.clone()]);
        if self.desk.deleted_among(this).await?.contains(id)
            && let Some(mut table) = self.saved.read(id).await?
        {
            table.forget();
            self.saved.write(id, &mut table).await?;
        }
        Ok(true)
    }

    /// Starts the first few of what is due, and says how long to sleep.
    async fn start_what_is_due(&mut self, zone: &LocalZone) -> Duration {
        let now = self.clock.now();
        for kept in self.kept.values_mut() {
            kept.unsaved |= kept.table.follow(kept.on, zone, now, &self.held);
        }
        let look = look(self.kept.iter().map(|(id, kept)| (id, &kept.table)), now);
        self.tell(zone, now).await;

        let mut nap = look
            .next
            .map_or(self.settings.longest_nap, |next| time_between(now, next));
        // The next time of the others is saved before it comes.
        let due: BTreeSet<&WorkflowId> = look.due.iter().map(|(id, _)| id).collect();
        let to_save: Vec<WorkflowId> = self
            .kept
            .iter()
            .filter(|(id, kept)| kept.unsaved && !due.contains(id))
            .map(|(id, _)| id.clone())
            .collect();
        for id in to_save {
            if !self.save(&id).await {
                nap = nap.min(self.settings.retry_nap);
            }
        }

        let wakes = Instant::now();
        let (ready, later): (Vec<_>, Vec<_>) = look.due.into_iter().partition(|(id, _)| {
            self.kept
                .get(id)
                .and_then(|kept| kept.ask_again)
                .is_none_or(|at| at <= wakes)
        });
        if !later.is_empty() {
            nap = nap.min(self.settings.retry_nap);
        }
        let at_once = self.settings.starts_at_once.max(1);
        let more = ready.len() > at_once;
        for (id, due_at) in ready.into_iter().take(at_once) {
            nap = nap.min(self.start(&id, due_at, zone).await);
        }
        self.tell(zone, self.clock.now()).await;
        if more {
            nap = nap.min(self.settings.between_starts);
        }
        nap
    }

    /// Asks for the run of one time and writes down how it went. Says how
    /// soon to look again because of it.
    async fn start(&mut self, id: &WorkflowId, due_at: Timestamp, zone: &LocalZone) -> Duration {
        let retry = self.settings.retry_nap;
        // Written down first. A Sovra that is closed from here on asks for
        // this very time again.
        if !self.save(id).await {
            return retry;
        }
        let Some(kept) = self.kept.get_mut(id) else {
            return Duration::ZERO;
        };
        let (reply, answer) = oneshot::channel();
        let due = DueStart {
            workflow: id.clone(),
            since: kept.on.since,
            due_at,
            held: self.held.at_time(due_at),
        };
        // The service has gone, and this loop goes with it.
        if self
            .service
            .send(Message::Due { due, reply })
            .await
            .is_err()
        {
            return retry;
        }
        let went = match answer.await.unwrap_or(DueWent::NotNow { in_the_end: None }) {
            DueWent::Went(went) => went,
            DueWent::TurnedAgain => {
                self.unread.also(BTreeSet::from([id.clone()]));
                return Duration::ZERO;
            }
            DueWent::NotNow { in_the_end } => {
                kept.tries = kept.tries.saturating_add(1);
                kept.ask_again = Some(Instant::now() + retry);
                match in_the_end {
                    Some(why) if kept.tries >= TRIES => TurnWent::NotStarted(why),
                    Some(_) | None => return retry,
                }
            }
        };
        kept.tries = 0;
        kept.ask_again = None;
        kept.table.dealt_with(due_at, went, zone);
        kept.unsaved = true;
        let nap = if self.save(id).await {
            self.settings.longest_nap
        } else {
            retry
        };
        if let TurnWent::NotStarted(why) = went {
            tracing::info!(workflow = %id, ?why, "a workflow did not start at its time");
            let noted = Message::NotStarted {
                workflow: id.clone(),
            };
            let _ = self.service.send(noted).await;
        }
        self.until_next(id).min(nap)
    }

    /// How long until this workflow starts next. No time at all when that has
    /// come while the one before it was being started.
    fn until_next(&self, id: &WorkflowId) -> Duration {
        let now = self.clock.now();
        let next = self
            .kept
            .get(id)
            .and_then(|kept| kept.table.next_start(now));
        match next {
            Some(NextStart::At(at)) => time_between(now, at),
            Some(NextStart::Due(_)) => Duration::ZERO,
            Some(NextStart::Over | NextStart::Passed) | None => self.settings.longest_nap,
        }
    }

    /// Saves what changed about one workflow. False when it could not be.
    async fn save(&mut self, id: &WorkflowId) -> bool {
        let Some(kept) = self.kept.get_mut(id).filter(|kept| kept.unsaved) else {
            return true;
        };
        match self.saved.write(id, &mut kept.table).await {
            Ok(()) => {
                kept.unsaved = false;
                true
            }
            Err(error) => {
                tracing::warn!(workflow = %id, %error, "when a workflow starts could not be saved; trying again");
                false
            }
        }
    }

    /// Tells the screens when each workflow starts next, when that is not
    /// what they were told before.
    ///
    /// While the clock settles, what it says is shown and not kept: a clock
    /// that is about to be put right leaves nothing behind.
    async fn tell(&mut self, zone: &LocalZone, now: Timestamp) {
        let rows: BTreeMap<WorkflowId, SetTimeRow> = self
            .kept
            .iter()
            .filter_map(|(id, kept)| {
                let mut shown = kept.table.clone();
                shown.follow(kept.on, zone, now, &self.held);
                let row = SetTimeRow {
                    next: shown.next_start(now)?,
                    not_started: shown.not_started_last(),
                };
                Some((id.clone(), row))
            })
            .collect();
        if self.told.as_ref() == Some(&rows) {
            return;
        }
        self.told = Some(rows.clone());
        self.known.send_replace(rows.clone());
        let event = Event::Workflow(WorkflowEvent::SetTimes { rows });
        let _ = self.events.send(event).await;
    }
}
