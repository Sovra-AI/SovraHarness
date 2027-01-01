//! Retry rules for timed sends. A send that fails because the link is down, or
//! that the service never confirmed, stays an open run with the exact words to
//! send and goes out again after a growing wait. Nothing here reads a clock or
//! does IO: the runtime passes `now` in and dispatches what these return.

use serde::{Deserialize, Serialize};

use super::{
    DueFire, HOUR_MS, MINUTE_MS, ResearchSend, RunOutcome, ScheduleBook, ScheduleItem, ScheduleRun,
    ScheduleStatus, ScheduledSend, Timestamp, WebLookups, fire_prompt, web::WEB_SEARCH_WAS_OFF,
};

/// First wait after a failed attempt. Each further wait doubles.
const RETRY_BASE_MS: i64 = 5_000;
/// Longest wait between two attempts, before the spread is applied.
pub(super) const RETRY_CAP_MS: i64 = 5 * MINUTE_MS;
/// How long after its start a timed send keeps trying. A text meant for now is
/// not wanted many hours late.
pub(super) const RETRY_WINDOW_MS: i64 = 2 * HOUR_MS;

/// Repeats of one message the service never answered. A link that stays
/// silent this long is not going to answer the next one either.
const MAX_UNANSWERED_RESENDS: u32 = 3;

const STOPPED: &str = "Stopped before it could be sent.";
const CLOSED_MID_SEND: &str =
    "Sovra closed while this was being sent. Check the chat before sending it again.";

/// The exact work of an unfinished timed send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingDelivery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send: Option<ScheduledSend>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub research: Option<ResearchSend>,
    /// The id an unconfirmed attempt went out under, reused by the retry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire_id: Option<String>,
    /// No attempt starts after this.
    pub give_up_at: Timestamp,
    /// Repeats made under `wire_id` because the service never answered.
    #[serde(default, skip_serializing_if = "super::is_zero")]
    pub resends: u32,
}

impl PendingDelivery {
    /// `item` is the stored task after this fire moved it on. `None` for a
    /// prompt run, which is a chat turn and is never repeated.
    pub(super) fn for_fire(fire: &DueFire, item: &ScheduleItem, now: Timestamp) -> Option<Self> {
        if fire.send.is_none() && fire.research.is_none() {
            return None;
        }
        let window = Timestamp(now.0.saturating_add(RETRY_WINDOW_MS));
        let series = item.send.as_ref().is_some_and(|send| send.stop_after_last);
        let repeats = !item.cadence.is_one_shot() && item.status == ScheduleStatus::Active;
        // A repeating text is replaced by its next turn, so a late one stops
        // just before it. A one-off and a series have no replacement.
        let give_up_at = if repeats && !series {
            Timestamp(
                window
                    .0
                    .min(item.next_run_at.0.saturating_sub(1))
                    .max(now.0),
            )
        } else {
            window
        };
        Some(Self {
            send: fire.send.as_ref().map(|send| ScheduledSend {
                channel: send.channel,
                recipient: send.recipient.clone(),
                text: send.text.clone(),
                alternatives: Vec::new(),
                stop_after_last: false,
            }),
            research: fire.research.clone(),
            wire_id: None,
            give_up_at,
            resends: 0,
        })
    }
}

/// Why an attempt failed, as far as retrying is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// Nothing went out, and trying again may work (link down, service busy).
    Transient,
    /// It may have gone out. Only a repeat under the same message id is safe,
    /// so an attempt that had no id of its own ends the run.
    Unconfirmed,
    /// Trying again cannot help (unknown recipient, refused wording).
    Permanent,
}

/// How one attempt of a timed send ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttemptOutcome {
    /// The service confirmed it took the message.
    Sent,
    Failed {
        reason: String,
        kind: FailureKind,
        /// The message id this attempt went out under, on services that let
        /// the sender choose it. The retry reuses it, so even an attempt that
        /// did arrive cannot be followed by a second copy.
        wire_id: Option<String>,
    },
}

/// What [`finish_attempt`] decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptVerdict {
    /// The run stays open and goes out again at `at`.
    Retry { at: Timestamp },
    /// The run is closed, sent or failed for good.
    Finished,
    /// No attempt of that run is going out right now.
    Unknown,
}

/// Records how the attempt going out for `session_id` ended. A failure worth
/// another try keeps the run open with its words and plans the retry.
pub fn finish_attempt(
    book: &mut ScheduleBook,
    session_id: &str,
    outcome: AttemptOutcome,
    now: Timestamp,
) -> AttemptVerdict {
    let Some(run) = book.runs.iter_mut().rev().find(|run| {
        run.session_id == session_id && run.finished_at.is_none() && run.retry_at.is_none()
    }) else {
        return AttemptVerdict::Unknown;
    };
    let (reason, kind, wire_id) = match outcome {
        AttemptOutcome::Sent => {
            close(run, RunOutcome::Succeeded, None, now);
            return AttemptVerdict::Finished;
        }
        AttemptOutcome::Failed {
            reason,
            kind,
            wire_id,
        } => (reason, kind, wire_id),
    };
    let reason = Some(reason.trim().to_owned()).filter(|reason| !reason.is_empty());
    let attempt = run.attempt.max(1);
    let wait = retry_delay_ms(attempt, &run.session_id);
    let retry = run.pending.as_mut().and_then(|pending| {
        // A search note is written afresh each time, so an id cannot follow it.
        if pending.send.is_some() && wire_id.is_some() {
            pending.wire_id = wire_id;
        }
        match kind {
            FailureKind::Transient => {}
            FailureKind::Unconfirmed
                if pending.wire_id.is_some() && pending.resends < MAX_UNANSWERED_RESENDS =>
            {
                pending.resends += 1;
            }
            FailureKind::Unconfirmed | FailureKind::Permanent => return None,
        }
        let at = Timestamp(now.0.saturating_add(wait));
        (at.0 <= pending.give_up_at.0).then_some(at)
    });
    if let Some(at) = retry {
        run.retry_at = Some(at);
        run.error = reason;
        AttemptVerdict::Retry { at }
    } else {
        close(run, RunOutcome::Failed, reason, now);
        AttemptVerdict::Finished
    }
}

/// Fixes the words of an open run once they have been written at fire time (a
/// looked-up note). A retry then repeats exactly those words, under the same
/// message id, and does not look anything up again.
pub fn pin_run_text(book: &mut ScheduleBook, session_id: &str, send: ScheduledSend) {
    if let Some(pending) = book
        .runs
        .iter_mut()
        .rev()
        .find(|run| run.session_id == session_id && run.finished_at.is_none())
        .and_then(|run| run.pending.as_mut())
    {
        pending.send = Some(send);
        pending.research = None;
    }
}

/// Puts a run back to wait when web search was switched off before anything of
/// it was sent. It goes on from there once the switch is back, or is left out
/// when its time runs out first. Returns whether the run was open.
pub fn hold_for_web_search(book: &mut ScheduleBook, session_id: &str, now: Timestamp) -> bool {
    let Some(run) = book.runs.iter_mut().rev().find(|run| {
        run.session_id == session_id
            && run.finished_at.is_none()
            && run.retry_at.is_none()
            && run.pending.is_some()
    }) else {
        return false;
    };
    run.retry_at = Some(now);
    run.error = Some(WEB_SEARCH_WAS_OFF.to_owned());
    true
}

/// A run of a look-up task goes nowhere while `web` does not allow it, also
/// when its words were found earlier and only the sending is left.
fn held_back(item: Option<&ScheduleItem>, web: WebLookups) -> bool {
    !web.allowed() && item.is_some_and(|item| item.research.is_some())
}

/// Waiting sends whose time has come, ready to dispatch again. Also closes
/// waiting runs that were stopped, lost their task, or ran out of time.
pub fn due_retries(book: &mut ScheduleBook, now: Timestamp, web: WebLookups) -> Vec<DueFire> {
    let ScheduleBook {
        schedules, runs, ..
    } = book;
    let mut fires = Vec::new();
    for run in runs.iter_mut() {
        let (None, Some(at)) = (run.finished_at, run.retry_at) else {
            continue;
        };
        let item = schedules.iter().find(|item| item.id == run.schedule_id);
        let (Some(pending), Some(item)) = (&run.pending, item) else {
            close(run, RunOutcome::Failed, Some(STOPPED.to_owned()), now);
            continue;
        };
        if now.0 > pending.give_up_at.0 {
            let reason = run.error.take();
            let outcome = if reason.as_deref() == Some(WEB_SEARCH_WAS_OFF) {
                RunOutcome::Skipped
            } else {
                RunOutcome::Failed
            };
            close(run, outcome, reason, now);
            continue;
        }
        if at.0 > now.0 {
            continue;
        }
        if held_back(Some(item), web) {
            if web == WebLookups::Off {
                run.error = Some(WEB_SEARCH_WAS_OFF.to_owned());
            }
            continue;
        }
        if run.error.as_deref() == Some(WEB_SEARCH_WAS_OFF) {
            run.error = None;
        }
        run.retry_at = None;
        run.attempt = run.attempt.max(1).saturating_add(1);
        fires.push(DueFire {
            schedule_id: item.id.clone(),
            name: item.name.clone(),
            prompt: fire_prompt(&item.name, &item.prompt),
            session_id: run.session_id.clone(),
            send: pending.send.clone(),
            research: pending.research.clone(),
            attempt: run.attempt,
            wire_id: pending.wire_id.clone(),
        });
    }
    fires
}

/// The earliest moment [`due_retries`] has work, for the runtime's wake-up.
/// A run that waits for web search needs it only when its time runs out.
pub fn next_retry_at(book: &ScheduleBook, web: WebLookups) -> Option<Timestamp> {
    book.runs
        .iter()
        .filter(|run| run.finished_at.is_none())
        .filter_map(|run| match (&run.pending, run.retry_at) {
            // A stopped run is closed on the next pass, whatever its time.
            (None, Some(_)) => Some(Timestamp(0)),
            (Some(pending), Some(_))
                if held_back(
                    book.schedules
                        .iter()
                        .find(|item| item.id == run.schedule_id),
                    web,
                ) =>
            {
                Some(Timestamp(pending.give_up_at.0.saturating_add(1)))
            }
            (Some(_), at) => at,
            (None, None) => None,
        })
        .min_by_key(|at| at.0)
}

/// After a restart: a send that was waiting to retry keeps waiting, with its
/// words. A run caught while going out is closed as failed, because whether it
/// arrived is unknown and it must not go out twice. Returns whether any changed.
pub fn recover_runs(book: &mut ScheduleBook, now: Timestamp) -> bool {
    let mut changed = false;
    for run in &mut book.runs {
        if run.finished_at.is_some() || run.retry_at.is_some() {
            continue;
        }
        let reason = if run.pending.is_some() {
            CLOSED_MID_SEND
        } else {
            super::CLOSED_REASON
        };
        close(run, RunOutcome::Failed, Some(reason.to_owned()), now);
        changed = true;
    }
    changed
}

/// Stops the waiting sends of one task. [`due_retries`] closes them.
pub(super) fn cancel_waiting(book: &mut ScheduleBook, schedule_id: &str) {
    for run in &mut book.runs {
        if run.schedule_id == schedule_id && run.finished_at.is_none() && run.retry_at.is_some() {
            run.pending = None;
            run.error = Some(STOPPED.to_owned());
        }
    }
}

pub(super) fn close(
    run: &mut ScheduleRun,
    outcome: RunOutcome,
    error: Option<String>,
    now: Timestamp,
) {
    run.finished_at = Some(now);
    run.outcome = Some(outcome);
    run.error = match outcome {
        RunOutcome::Failed | RunOutcome::Skipped => error,
        RunOutcome::Succeeded => None,
    };
    run.retry_at = None;
    run.pending = None;
}

/// 5 s, 10 s, 20 s … capped at five minutes, each moved up to a fifth either
/// way so several waiting sends do not all return in the same instant. The
/// spread comes from the run's own id, which keeps this function pure.
fn retry_delay_ms(attempt: u32, salt: &str) -> i64 {
    let doubled = RETRY_BASE_MS.saturating_mul(1_i64 << attempt.saturating_sub(1).min(20));
    let step = doubled.min(RETRY_CAP_MS);
    let spread = step / 5;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in salt.bytes().chain(attempt.to_le_bytes()) {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    let width = u64::try_from(2 * spread + 1).unwrap_or(1);
    step - spread + i64::try_from(hash % width).unwrap_or(0)
}
