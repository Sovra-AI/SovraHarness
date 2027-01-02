//! The records of what each agent is in the middle of (`sovra_core::code::unfinished`),
//! kept true to what the agents do.
//!
//! Each agent has at most one slot here and one file on disk. Whoever changes a slot
//! asks for [`Events::write_record`], which makes the file match the slot as it is at
//! that moment: writes of one file follow each other and always carry the newest state,
//! so none can bring an older one back.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_channel::{Receiver, Sender};
use sovra_core::{
    Event,
    code::{
        CallState, CodeCall, CodeEvent,
        inbox::{Delivery, QueuedMessage},
        unfinished::{Ended, History, Interrupted, RunId, Step, Unfinished, steps},
    },
};

use super::{Events, store::Store, turn::Shared};

/// What a turn that begins is recorded with.
pub(super) struct Start<'a> {
    pub(super) shared: &'a Arc<Shared>,
    pub(super) serial: &'a Arc<AtomicU64>,
    pub(super) request: &'a str,
    /// What the conversation shows instead of the request.
    pub(super) shown: Option<&'a str>,
    /// The skills kept for the developer that they named in it, by id.
    pub(super) named: &'a [String],
    /// Background results taken for the request.
    pub(super) notices: &'a [String],
    pub(super) history: History,
    /// Goes on with the request before it, after background work finished.
    pub(super) automatic: bool,
}

/// An agent at work in this run, described afresh for every write.
struct Working {
    base: Unfinished,
    /// Where the turn begins in the conversation.
    since: usize,
    shared: Arc<Shared>,
    serial: Arc<AtomicU64>,
    /// The turn is over: only background commands and waiting messages are left.
    over: bool,
    /// The person stopped it, or it failed: nothing is offered.
    stopped: bool,
    /// Taken from the queue and not yet a turn of its own.
    sending: Option<QueuedMessage>,
    /// The interruption this turn is the first after, left or not. Until the turn
    /// ends well, what it knows is kept.
    after: Option<Interrupted>,
}

/// How a turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Done,
    Failed,
    /// The person stopped it.
    Stopped,
    /// It ended, but its conversation could not be saved: its own helper may not
    /// remember it after a restart, so what may have happened is kept as a doubt for
    /// the next turn, without offering to carry on.
    Unsaved,
}

enum Slot {
    Working(Box<Working>),
    /// As read at the start of this run, or as it stood when Sovra began to close.
    Interrupted(Box<Unfinished>),
    Unreadable(String),
}

#[derive(Default)]
struct Inner {
    store: Option<Store>,
    run: Option<RunId>,
    slots: HashMap<String, Slot>,
    /// What each file holds, locked while it is being written.
    files: HashMap<String, Arc<tokio::sync::Mutex<Vec<u8>>>>,
    /// Unreadable files to move out of the way before anything is written there.
    aside: HashSet<String>,
    /// Sovra is closing: the slots say how each agent stood before it was stopped.
    closing: bool,
}

pub(super) struct Records {
    inner: Mutex<Inner>,
    touched: Sender<String>,
    touches: Receiver<String>,
}

impl Default for Records {
    fn default() -> Self {
        let (touched, touches) = async_channel::unbounded();
        Self {
            inner: Mutex::default(),
            touched,
            touches,
        }
    }
}

/// What a file should hold.
enum Wanted {
    Record(Box<Unfinished>),
    Nothing,
    /// It is not Sovra's to change yet.
    AsItIs,
}

impl Records {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The agent did something its record has to tell. Never waits.
    pub(super) fn touch(&self, session: &str) {
        if self.lock().slots.contains_key(session) {
            let _ = self.touched.try_send(session.to_owned());
        }
    }

    /// From now on records are written to `store`, as this run's.
    pub(super) fn open(&self, store: Store, run: Option<RunId>) {
        let mut inner = self.lock();
        inner.store = Some(store);
        inner.run = run;
    }

    /// Lets go of the storage and its lock.
    pub(super) fn close(&self) {
        self.lock().store = None;
    }

    /// This run's id, for the mark on everything it starts.
    pub(super) fn run(&self) -> Option<RunId> {
        self.lock().run.clone()
    }

    /// What is known of an interruption the agent's next turn comes after, whether
    /// it is offered or was left: what its first request must be told and how
    /// carefully it must go.
    pub(super) fn doubt(&self, session: &str) -> Option<Interrupted> {
        match self.lock().slots.get(session)? {
            Slot::Interrupted(record) => Some(Interrupted::Known(record.clone())),
            Slot::Unreadable(why) => Some(Interrupted::Unreadable(why.clone())),
            // A turn that did not end well after an interruption still has it.
            Slot::Working(working) if !working.base.earlier.is_empty() => {
                Some(Interrupted::Known(Box::new(working.base.clone())))
            }
            Slot::Working(_) => None,
        }
    }

    /// An engine could not reopen its conversation: what finished in the interrupted
    /// turn is news to it, so its record keeps those steps as doubts too.
    pub(super) fn doubt_more(&self, session: &str, steps: Vec<Step>) {
        self.working(session, |working| {
            for step in steps {
                if !working
                    .base
                    .earlier
                    .iter()
                    .any(|known| known.call_id == step.call_id)
                {
                    working.base.earlier.push(step);
                }
            }
        });
        self.touch(session);
    }

    /// What is known of an agent that Sovra stopped over and nobody has dealt with.
    pub(super) fn interrupted(&self, session: &str) -> Option<Interrupted> {
        match self.lock().slots.get(session)? {
            Slot::Interrupted(record) if !record.dismissed => {
                Some(Interrupted::Known(record.clone()))
            }
            Slot::Unreadable(why) => Some(Interrupted::Unreadable(why.clone())),
            Slot::Interrupted(_) | Slot::Working(_) => None,
        }
    }

    /// Messages that waited for an agent when it was last open, for its new inbox.
    pub(super) fn queued(&self, session: &str) -> Vec<QueuedMessage> {
        let mut inner = self.lock();
        let Some(slot) = inner.slots.get_mut(session) else {
            return Vec::new();
        };
        if let Slot::Working(working) = slot {
            // Archived in this run and opened again: its old inbox is gone.
            let mut record = working.base.clone();
            record.queued = working.shared.with_inbox(|inbox| inbox.messages().to_vec());
            record.dismiss();
            *slot = Slot::Interrupted(Box::new(record));
        }
        match slot {
            Slot::Interrupted(record) => record.queued.clone(),
            Slot::Working(_) | Slot::Unreadable(_) => Vec::new(),
        }
    }

    pub(super) fn keep_interrupted(&self, session: &str, record: Result<Unfinished, String>) {
        let slot = match record {
            Ok(record) => Slot::Interrupted(Box::new(record)),
            Err(why) => Slot::Unreadable(why),
        };
        self.lock().slots.insert(session.to_owned(), slot);
    }

    /// The person leaves the agent as it is. What may have happened, and messages that
    /// wait, are still remembered for the next turn.
    pub(super) fn dismiss(&self, session: &str) {
        let mut inner = self.lock();
        match inner.slots.get_mut(session) {
            Some(Slot::Interrupted(record)) => {
                record.dismiss();
                if !record.matters() {
                    inner.slots.remove(session);
                }
            }
            Some(Slot::Unreadable(_)) => {
                inner.slots.remove(session);
                inner.aside.insert(session.to_owned());
            }
            Some(Slot::Working(_)) | None => {}
        }
    }

    /// The conversation now ends at request `turn`, by the person's choice: whatever
    /// was unfinished lies behind it.
    pub(super) fn put_behind(&self, session: &str, turn: u32) {
        self.dismiss(session);
        match self.lock().slots.get_mut(session) {
            Some(Slot::Interrupted(record)) => record.put_behind(turn),
            Some(Slot::Working(working)) => {
                working.base.turn = turn;
                working.stopped = true;
            }
            Some(Slot::Unreadable(_)) | None => {}
        }
    }

    /// The queue of an agent that has not worked in this run changed.
    pub(super) fn requeue(&self, session: &str, messages: &[QueuedMessage]) {
        let mut inner = self.lock();
        if let Some(Slot::Interrupted(record)) = inner.slots.get_mut(session) {
            // Put back, a message is held. How it was meant to go is kept, for Carry on.
            let before = std::mem::take(&mut record.queued);
            record.queued = messages
                .iter()
                .map(|message| {
                    let mut message = message.clone();
                    if message.delivery == Delivery::Held
                        && let Some(meant) = before.iter().find(|old| old.text == message.text)
                    {
                        message.delivery = meant.delivery;
                    }
                    message
                })
                .collect();
            if !record.matters() {
                inner.slots.remove(session);
                // `touch` skips an agent without a slot, yet its file still holds
                // the messages just taken out: it has to go too.
                let _ = self.touched.try_send(session.to_owned());
            }
        }
    }

    /// A step began in the moment between noting how the agent stood and stopping it.
    pub(super) fn began(&self, session: &str, call: &CodeCall) {
        if !matches!(call.state, CallState::Running | CallState::Background) {
            return;
        }
        let mut inner = self.lock();
        if inner.closing
            && let Some(Slot::Interrupted(record)) = inner.slots.get_mut(session)
        {
            record.began(call);
        }
    }

    fn working<R>(&self, session: &str, change: impl FnOnce(&mut Working) -> R) -> Option<R> {
        match self.lock().slots.get_mut(session) {
            Some(Slot::Working(working)) => Some(change(working)),
            _ => None,
        }
    }

    /// A message left the queue to become the next turn. Until that turn has a record
    /// of its own, this one keeps it.
    pub(super) fn sending(&self, session: &str, text: &str) {
        self.working(session, |working| {
            working.sending = Some(QueuedMessage {
                id: 0,
                text: text.to_owned(),
                delivery: Delivery::Queue,
            });
        });
    }

    /// The person stopped the turn: it is not offered again, whatever happens next.
    pub(super) fn stopped(&self, session: &str) {
        self.working(session, |working| working.stopped = true);
        self.touch(session);
    }
}

impl Events {
    /// Starts the record of a turn, just before the turn is told. What an interrupted
    /// turn before it left uncertain goes with it, and is returned.
    pub(super) fn begin_record(&self, start: &Start<'_>) -> Option<Interrupted> {
        let session = start.shared.session_id.clone();
        let (since, asked) = self.with_state(|state| {
            let transcript = state.transcripts.get(&session);
            (
                transcript.map_or(0, sovra_core::code::CodeTranscript::cursor),
                transcript.and_then(|transcript| {
                    transcript
                        .entries
                        .iter()
                        .rev()
                        .find_map(|entry| match entry {
                            sovra_core::code::CodeEntry::Prompt(text) => Some(text.clone()),
                            _ => None,
                        })
                }),
            )
        });
        let turn = *super::turn::lock(&start.shared.turn);
        let mut inner = self.records.lock();
        let run = inner.run.clone()?;
        let earlier = inner.slots.remove(&session);
        let mut base = Unfinished::new(
            session.clone(),
            turn,
            start.request,
            start.shown,
            start.history,
            run,
        )
        .with_notices(start.notices);
        base.named = start.named.to_vec();
        if start.automatic {
            // Nobody typed this one: the agent is still on what it was asked before.
            match &earlier {
                Some(Slot::Working(before)) => {
                    base.request.clone_from(&before.base.request);
                    base.shown.clone_from(&before.base.shown);
                    base.named.clone_from(&before.base.named);
                }
                _ => {
                    if let Some(asked) = asked {
                        base.request = asked;
                    }
                }
            }
        }
        let interrupted = match earlier {
            Some(Slot::Interrupted(record)) => Some(Interrupted::Known(record)),
            Some(Slot::Unreadable(why)) => {
                inner.aside.insert(session.clone());
                Some(Interrupted::Unreadable(why))
            }
            // The turn before did not end well after an interruption: still unsure.
            Some(Slot::Working(before)) if !before.base.earlier.is_empty() => {
                base.earlier.clone_from(&before.base.earlier);
                before.after
            }
            Some(Slot::Working(_)) | None => None,
        };
        match &interrupted {
            Some(Interrupted::Known(record)) => {
                let earlier = std::mem::take(&mut base.earlier);
                record.hand_on(&mut base);
                for step in earlier {
                    if !base
                        .earlier
                        .iter()
                        .any(|known| known.call_id == step.call_id)
                    {
                        base.earlier.push(step);
                    }
                }
            }
            Some(unreadable @ Interrupted::Unreadable(_)) => base.earlier = unreadable.carried(),
            None => {}
        }
        inner.slots.insert(
            session.clone(),
            Slot::Working(Box::new(Working {
                base,
                since,
                shared: Arc::clone(start.shared),
                serial: Arc::clone(start.serial),
                over: false,
                stopped: false,
                sending: None,
                after: interrupted.clone(),
            })),
        );
        drop(inner);
        self.records.touch(&session);
        if interrupted
            .as_ref()
            .is_some_and(|interrupted| !interrupted.dismissed())
        {
            let _ = self.try_send(Event::Code(CodeEvent::Unfinished {
                session_id: session,
                interrupted: None,
            }));
        }
        interrupted
    }

    /// The turn is over and its conversation is about to be saved.
    pub(super) async fn finishing(&self, session: &str) {
        self.records
            .working(session, |working| working.base.ended = Ended::Finished);
        self.write_record_or_warn(session).await;
    }

    /// The turn is over and saved: its record goes, unless a background command still
    /// runs or a message waits. A turn after an interruption that did not end well
    /// leaves the interruption as it was, so carrying on can be tried again and the
    /// next turn is as careful: it may not have reached the agent at all.
    pub(super) async fn turn_over(&self, session: &str, outcome: Outcome) {
        if outcome == Outcome::Unsaved {
            self.unsaved_turn(session);
            self.write_record_or_warn(session).await;
            return;
        }
        let after = self.records.working(session, |working| {
            working.over = true;
            working.stopped = outcome != Outcome::Done;
            working.base.ended = Ended::Unknown;
            working.base.notices.clear();
            if working.base.history == History::BeforeTurn {
                working.base.history = History::Complete;
            }
            if outcome == Outcome::Done {
                working.base.earlier.clear();
                working.shared.set_careful(false);
                return None;
            }
            working.after.clone()
        });
        if let Some(after) = after.flatten() {
            self.keep_after(session, after, outcome);
        }
        self.write_record_or_warn(session).await;
    }

    /// A turn ended whose conversation was not saved. Nothing is offered, yet the next
    /// turn is told what may have happened, as after Leave it.
    fn unsaved_turn(&self, session: &str) {
        let Some(mut record) = self.describe_whole(session) else {
            return;
        };
        record.ended = Ended::Unknown;
        record.dismiss();
        let mut inner = self.records.lock();
        if record.matters() {
            inner
                .slots
                .insert(session.to_owned(), Slot::Interrupted(record));
        } else {
            inner.slots.remove(session);
        }
    }

    /// Puts back the interruption a failed or stopped turn came after, with what that
    /// turn may have done added to what may have happened.
    fn keep_after(&self, session: &str, after: Interrupted, outcome: Outcome) {
        let Some(now) = self.describe_whole(session) else {
            return;
        };
        let mut record = match after {
            Interrupted::Known(record) => *record,
            Interrupted::Unreadable(_) => {
                let mut record = (*now).clone();
                record.steps.clear();
                record
            }
        };
        let mut doubt = now.earlier.clone();
        for step in now.may_have_happened(false) {
            if !doubt.iter().any(|known| known.call_id == step.call_id) {
                doubt.push(step);
            }
        }
        doubt.drain(..doubt.len().saturating_sub(100));
        record.earlier = doubt;
        record.turn = now.turn;
        record.queued.clone_from(&now.queued);
        record.next_call = now.next_call;
        record.engine_session.clone_from(&now.engine_session);
        record.run.clone_from(&now.run);
        record.earlier_runs.clone_from(&now.earlier_runs);
        record.ended = Ended::Unknown;
        if outcome == Outcome::Stopped {
            record.dismiss();
        }
        let offered = !record.dismissed;
        let mut inner = self.records.lock();
        if record.matters() {
            inner.slots.insert(
                session.to_owned(),
                Slot::Interrupted(Box::new(record.clone())),
            );
        } else {
            inner.slots.remove(session);
        }
        drop(inner);
        if offered {
            let _ = self.try_send(Event::Code(CodeEvent::Unfinished {
                session_id: session.to_owned(),
                interrupted: Some(Interrupted::Known(Box::new(record))),
            }));
        }
    }

    /// Sovra is closing. Keeps how the agent stands now, before anything of it is
    /// stopped.
    pub(super) fn close_record(&self, session: &str) {
        let Some(mut record) = self.describe(session) else {
            return;
        };
        record.ended = Ended::Closed;
        let mut inner = self.records.lock();
        inner.closing = true;
        inner
            .slots
            .insert(session.to_owned(), Slot::Interrupted(record));
    }

    /// The conversation was saved after the agent stopped, so the helper will remember
    /// the turn.
    pub(super) async fn remembered(&self, session: &str) {
        if let Some(Slot::Interrupted(record)) = self.records.lock().slots.get_mut(session)
            && record.history == History::BeforeTurn
        {
            record.history = History::Complete;
        }
        self.write_record_or_warn(session).await;
    }

    /// The record of a working agent as of now, every step of its turn included.
    fn describe_whole(&self, session: &str) -> Option<Box<Unfinished>> {
        let mut record = self.describe_now(session)?;
        record.dismissed = false;
        Some(record)
    }

    /// The record of a working agent as of now; `None` when there is nothing to keep.
    fn describe(&self, session: &str) -> Option<Box<Unfinished>> {
        let over = self.records.working(session, |working| working.over)?;
        let record = self.describe_now(session)?;
        if over {
            return (*record).over().map(Box::new);
        }
        Some(record)
    }

    fn describe_now(&self, session: &str) -> Option<Box<Unfinished>> {
        // The state is never locked while the records are: an event locks them the
        // other way round.
        let (mut record, since, stopped, sending, shared, serial) =
            self.records.working(session, |working| {
                (
                    Box::new(working.base.clone()),
                    working.since,
                    working.stopped,
                    working.sending.clone(),
                    Arc::clone(&working.shared),
                    Arc::clone(&working.serial),
                )
            })?;
        record.steps = self.with_state(|state| {
            let question = state.questions.get(session).map(|(call, _)| call.as_str());
            state
                .transcripts
                .get(session)
                .map(|transcript| steps(transcript, since, question))
                .unwrap_or_default()
        });
        record.queued = sending
            .into_iter()
            .chain(shared.with_inbox(|inbox| inbox.messages().to_vec()))
            .collect();
        record
            .engine_session
            .clone_from(&super::turn::lock(&shared.engine_session));
        record.next_call = serial.load(Ordering::Relaxed);
        record.dismissed = stopped;
        Some(record)
    }

    fn wanted(&self, session: &str) -> Wanted {
        match self.records.lock().slots.get(session) {
            Some(Slot::Interrupted(record)) => return Wanted::Record(record.clone()),
            Some(Slot::Unreadable(_)) => return Wanted::AsItIs,
            None => return Wanted::Nothing,
            Some(Slot::Working(_)) => {}
        }
        self.describe(session)
            .map_or(Wanted::Nothing, Wanted::Record)
    }

    /// Makes the agent's file say what is so now. When this returns, it does.
    pub(super) async fn write_record(&self, session: &str) -> Result<(), String> {
        let (store, file) = {
            let mut inner = self.records.lock();
            let Some(store) = inner.store.clone() else {
                return Ok(());
            };
            (
                store,
                Arc::clone(inner.files.entry(session.to_owned()).or_default()),
            )
        };
        let mut written = file.lock_owned().await;
        let (events, session) = (self.clone(), session.to_owned());
        tokio::task::spawn_blocking(move || {
            let wanted = events.wanted(&session);
            if events.records.lock().aside.contains(&session) {
                store.set_unfinished_aside(&session)?;
                events.records.lock().aside.remove(&session);
            }
            match wanted {
                Wanted::AsItIs => Ok(()),
                Wanted::Nothing => {
                    written.clear();
                    store.remove_unfinished(&session)
                }
                Wanted::Record(record) => {
                    let bytes = serde_json::to_vec(&record)
                        .map_err(|_| "Could not encode the note about unfinished work.")?;
                    if *written != bytes {
                        // Forgotten first: a failed write may have left either.
                        written.clear();
                        if let Err(message) = store.write_unfinished(&session, &bytes) {
                            // An old note could claim that a step did not run. Without
                            // one, Sovra says that it does not know.
                            let _ = store.remove_unfinished(&session);
                            return Err(message);
                        }
                        *written = bytes;
                    }
                    Ok(())
                }
            }
        })
        .await
        .map_err(|_| "Saving the note about unfinished work stopped unexpectedly.")?
    }

    pub(super) async fn write_record_or_warn(&self, session: &str) {
        if let Err(message) = self.write_record(session).await {
            tracing::warn!(%message, "an agent's unfinished work was not noted");
        }
    }

    /// Writes the records that events have touched, until its owner aborts it.
    pub(super) async fn keep_records(self) {
        while let Ok(session) = self.records.touches.recv().await {
            let mut sessions = BTreeSet::from([session]);
            while let Ok(session) = self.records.touches.try_recv() {
                sessions.insert(session);
            }
            for session in sessions {
                self.write_record_or_warn(&session).await;
            }
        }
    }
}
