//! Local automations: one-shot delays, repeating cadence, next-run, and ticks.
//!
//! Pure and clock-free. Callers supply [`Timestamp`] and the person's
//! [`LocalZone`]. A clock-time task is kept as wall-clock intent and placed on
//! the timeline by the zone's rules. The runtime owns sleeping, persistence,
//! dispatch and finding the zone.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

use crate::time_zone::{LocalTime, LocalZone};
use crate::time_zone::{civil_from_days, days_from_civil};

use crate::chat_history::format_relative_time;
use crate::communications::{concrete_scheduled_recipient, validate_message};
use crate::connections::{ChannelKind, SyncedGroup};
use crate::memory::Timestamp;
use crate::web_search::RankedSearch;

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;
const MAX_RUNS: usize = 200;
/// A run with no end after this long is closed as failed so it stops blocking
/// later runs. Chat turns, sends and searches all finish well inside it.
const MAX_RUN_MS: i64 = 2 * HOUR_MS;
const OVERDUE_REASON: &str = "It took more than two hours, so Sovra stopped waiting for it.";
const CLOSED_REASON: &str = "Sovra was closed before this finished.";
/// How late a timed message or search note may still go out. A prompt run
/// catches up once however late, because only its owner sees it; a message
/// reaches someone else, and "good morning" three days on is worse than none.
const MESSAGE_GRACE_MS: i64 = 3_600_000;
const TOO_LATE_REASON: &str =
    "Sovra was not open at the set time. This was more than an hour late, so it was not sent.";

/// Operational state of a scheduled routine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleStatus {
    Active,
    Paused,
}

impl ScheduleStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Paused => "Paused",
        }
    }
}

/// Civil weekday, Monday first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Weekday {
    pub fn label(self) -> &'static str {
        match self {
            Self::Monday => "Monday",
            Self::Tuesday => "Tuesday",
            Self::Wednesday => "Wednesday",
            Self::Thursday => "Thursday",
            Self::Friday => "Friday",
            Self::Saturday => "Saturday",
            Self::Sunday => "Sunday",
        }
    }

    fn plural(self) -> &'static str {
        match self {
            Self::Monday => "Mondays",
            Self::Tuesday => "Tuesdays",
            Self::Wednesday => "Wednesdays",
            Self::Thursday => "Thursdays",
            Self::Friday => "Fridays",
            Self::Saturday => "Saturdays",
            Self::Sunday => "Sundays",
        }
    }

    fn from_unix_days(days: i64) -> Self {
        match days.rem_euclid(7) {
            0 => Self::Thursday,
            1 => Self::Friday,
            2 => Self::Saturday,
            3 => Self::Sunday,
            4 => Self::Monday,
            5 => Self::Tuesday,
            _ => Self::Wednesday,
        }
    }
}

/// How often a schedule fires, in the person's local civil time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleCadence {
    Daily {
        hour: u8,
        minute: u8,
    },
    Weekdays {
        hour: u8,
        minute: u8,
    },
    Weekly {
        weekday: Weekday,
        hour: u8,
        minute: u8,
    },
    EveryHours {
        hours: u32,
    },
    /// A single fire `delay_ms` after next-run is computed. `0` means soon.
    Once {
        delay_ms: i64,
    },
    /// A single fire at a time on the clock ("tomorrow at 9", "next Friday at
    /// 4pm"), in the person's zone whatever the date's daylight saving.
    OnceAt {
        at: LocalTime,
    },
}

impl ScheduleCadence {
    pub fn label(self) -> String {
        match self {
            Self::Daily { hour, minute } => format!("Every day at {}", clock(hour, minute)),
            Self::Weekdays { hour, minute } => format!("Weekdays at {}", clock(hour, minute)),
            Self::Weekly {
                weekday,
                hour,
                minute,
            } => format!("{} at {}", weekday.plural(), clock(hour, minute)),
            Self::EveryHours { hours: 1 } => "Every hour".to_owned(),
            Self::EveryHours { hours } => format!("Every {hours} hours"),
            Self::Once { delay_ms } => once_label(delay_ms),
            Self::OnceAt { at } => format!(
                "Once, on {} at {}",
                civil_date(at.days),
                clock(at.hour, at.minute)
            ),
        }
    }

    fn is_one_shot(self) -> bool {
        matches!(self, Self::Once { .. } | Self::OnceAt { .. })
    }
}

/// Confirmed `WhatsApp` or Telegram text that transmits when the job fires.
///
/// Consent is the create step (who, which app, exact wording). Fire does not
/// wait for another `Send` click.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledSend {
    pub channel: ChannelKind,
    pub recipient: String,
    pub text: String,
}

/// A confirmed search whose short summary is sent when the job fires.
///
/// The query is saved. The findings are written at fire time, not frozen here.
/// `recipient` is a group name or exact group id; saving resolves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchRequest {
    pub channel: ChannelKind,
    pub recipient: String,
    pub query: String,
}

/// Saved search-then-send. `recipient` is the one resolved `WhatsApp` group id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchSend {
    pub channel: ChannelKind,
    pub recipient: String,
    pub query: String,
}

/// A recurring prompt the runtime fires on cadence, optionally a timed send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleItem {
    pub id: String,
    pub name: String,
    pub cadence: ScheduleCadence,
    pub prompt: String,
    /// When set, fire transmits this message instead of running a chat prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send: Option<ScheduledSend>,
    /// When set, fire searches and sends a short summary. Not combined with [`Self::send`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub research: Option<ResearchSend>,
    pub status: ScheduleStatus,
    pub created_at: Timestamp,
    /// When it runs next. Worked out from [`Self::due_local`] and the zone
    /// for clock-time tasks, so it is never shifted by offset arithmetic.
    pub next_run_at: Timestamp,
    /// The zone's UTC offset at `next_run_at`. Books written before zones were
    /// kept place their clock times with it once, when first read.
    pub tz_offset_minutes: i32,
    /// The next run as a time on the clock, for daily, weekday, weekly and
    /// dated one-off tasks. Delays and "every N hours" are instants and have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_local: Option<LocalTime>,
}

impl ScheduleItem {
    pub fn cadence_label(&self) -> String {
        self.cadence.label()
    }

    /// When it runs next, on the clock of `zone` (the person's).
    pub fn next_run_label(&self, now: Timestamp, zone: &LocalZone) -> String {
        if self.status == ScheduleStatus::Paused {
            return "Paused".to_owned();
        }
        if self.next_run_at.0 <= now.0 {
            return "Due now".to_owned();
        }
        let next = zone.local(self.next_run_at);
        let today = zone.local(now);
        if next.days == today.days {
            format!("Today at {}", clock(next.hour, next.minute))
        } else if next.days == today.days + 1 {
            format!("Tomorrow at {}", clock(next.hour, next.minute))
        } else if next.days > today.days + 6 {
            // A weekday name alone would point at the wrong week.
            format!(
                "{} at {}",
                civil_date(next.days),
                clock(next.hour, next.minute)
            )
        } else {
            format!(
                "{} at {}",
                Weekday::from_unix_days(next.days).label(),
                clock(next.hour, next.minute)
            )
        }
    }

    pub fn last_result_label(&self, runs: &[ScheduleRun], now: Timestamp) -> String {
        Self::result_label(
            runs.iter().rev().find(|run| run.schedule_id == self.id),
            now,
        )
    }

    /// [`Self::last_result_label`] for a run already looked up, so a page that
    /// lists every task finds each task's newest run in one pass
    /// ([`latest_runs`]) instead of scanning the runs once per row.
    pub fn result_label(run: Option<&ScheduleRun>, now: Timestamp) -> String {
        let Some(run) = run else {
            return "Never run".to_owned();
        };
        if run.finished_at.is_none() {
            return "Running now".to_owned();
        }
        let when = format_relative_time(run.finished_at.unwrap_or(run.started_at), now);
        let stamp = if when == "now" {
            "just now".to_owned()
        } else {
            format!("{when} ago")
        };
        match run.outcome {
            Some(RunOutcome::Succeeded) => format!("Succeeded · {stamp}"),
            Some(RunOutcome::Failed) => match run
                .error
                .as_deref()
                .map(str::trim)
                .filter(|reason| !reason.is_empty())
            {
                Some(reason) => format!("Didn't finish · {stamp} · {reason}"),
                None => format!("Didn't finish · {stamp}"),
            },
            Some(RunOutcome::Skipped) => format!("Skipped · {stamp}"),
            None => "Running now".to_owned(),
        }
    }
}

/// How a recorded run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    Succeeded,
    Failed,
    Skipped,
}

/// One firing of a schedule, including in-flight work (`finished_at` is `None`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleRun {
    pub id: String,
    pub schedule_id: String,
    pub session_id: String,
    pub started_at: Timestamp,
    pub finished_at: Option<Timestamp>,
    pub outcome: Option<RunOutcome>,
    /// Why a failed run didn't finish. Absent on older saved books.
    #[serde(default)]
    pub error: Option<String>,
    /// The moment a scheduled run was due, which can be earlier than
    /// `started_at` when it catches up. Its day is the day the run was for.
    /// Absent for "run now" and on older saved books.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned_at: Option<Timestamp>,
}

/// Persisted jobs plus bounded run history.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScheduleBook {
    #[serde(default)]
    pub schedules: Vec<ScheduleItem>,
    #[serde(default)]
    pub runs: Vec<ScheduleRun>,
    #[serde(default)]
    pub next_seq: u64,
}

impl ScheduleBook {
    fn alloc_id(&mut self, prefix: &str) -> String {
        self.next_seq = self.next_seq.saturating_add(1);
        format!("{prefix}-{}", self.next_seq)
    }

    fn in_flight(&self, schedule_id: &str) -> bool {
        self.runs.iter().any(|run| {
            run.schedule_id == schedule_id && run.finished_at.is_none() && run.outcome.is_none()
        })
    }

    /// Places every task on the clock of `zone`, the person's zone now: at
    /// startup, and when the zone changes (travel, or a new zone in settings).
    /// Clock-time tasks keep their wall-clock time, phone-alarm style: 9:00
    /// stays 9:00 in the new zone. Delays and "every N hours" keep their
    /// instant. Daylight saving needs no call here: the zone's rules already
    /// put each run on the right side of a change. Returns whether anything moved.
    ///
    /// When the zone really changed (the planned time lands on another
    /// instant), a repeating task runs at its first time after `now` on the
    /// new clock, skipping any day on that clock it already ran, so it never
    /// runs twice for one day. A dated one-off keeps its date. Whether a run
    /// was missed is decided by real time, not by zone: if its planned moment
    /// has already passed, it stays due and the next tick catches it up once
    /// (or marks a late message missed), exactly as with no move.
    pub fn follow_zone(&mut self, zone: &LocalZone, now: Timestamp) -> bool {
        let mut changed = false;
        for item in &mut self.schedules {
            let repeating = matches!(
                item.cadence,
                ScheduleCadence::Daily { .. }
                    | ScheduleCadence::Weekdays { .. }
                    | ScheduleCadence::Weekly { .. }
            );
            if repeating
                && let Some(due) = item.due_local
                && zone.instant(due) != item.next_run_at
            {
                if item.next_run_at.0 <= now.0 {
                    // Missed while closed: `tick` handles it, then plans the
                    // next run on the new clock.
                    continue;
                }
                let ran_on = ran_on(&self.runs, &item.id, zone);
                if let Some((local, at)) = next_on_a_new_day(item.cadence, zone, now, None, &ran_on)
                {
                    item.due_local = Some(local);
                    item.next_run_at = at;
                    item.tz_offset_minutes = zone.offset_minutes_at(at);
                    changed = true;
                }
                continue;
            }
            let due = match item.cadence {
                ScheduleCadence::OnceAt { at } => Some(at),
                ScheduleCadence::Daily { .. }
                | ScheduleCadence::Weekdays { .. }
                | ScheduleCadence::Weekly { .. } => Some(item.due_local.unwrap_or_else(|| {
                    // A book from before zones were kept: its next run was
                    // placed at this fixed offset, so that is its clock time.
                    LocalZone::fixed_offset(item.tz_offset_minutes).local(item.next_run_at)
                })),
                ScheduleCadence::EveryHours { .. } | ScheduleCadence::Once { .. } => None,
            };
            let before = (item.due_local, item.next_run_at, item.tz_offset_minutes);
            if let Some(due) = due {
                item.due_local = Some(due);
                item.next_run_at = zone.instant(due);
            }
            item.tz_offset_minutes = zone.offset_minutes_at(item.next_run_at);
            changed |= before != (item.due_local, item.next_run_at, item.tz_offset_minutes);
        }
        changed
    }

    /// Whether task `schedule_id` has a run that has not reported its end.
    pub fn is_running(&self, schedule_id: &str) -> bool {
        self.in_flight(schedule_id)
    }

    fn push_run(&mut self, run: ScheduleRun) {
        self.runs.push(run);
        let mut extra = self.runs.len().saturating_sub(MAX_RUNS);
        if extra > 0 {
            // Only finished runs make room. Dropping an open run would let its
            // task fire again while the first is still working (a message
            // could be sent twice) and its end would match nothing.
            self.runs.retain(|run| {
                if extra > 0 && run.finished_at.is_some() {
                    extra -= 1;
                    false
                } else {
                    true
                }
            });
        }
    }
}

/// Aggregate header figures. Success rate uses finished runs in the last 30 days.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScheduleStats {
    pub total_schedules: usize,
    pub active_schedules: usize,
    pub runs_today: u32,
    pub success_rate_pct: u8,
    /// Runs in the window that finished or failed: what the rate is out of.
    pub decided_runs: u32,
}

impl ScheduleStats {
    /// The success rate, or `None` when no run has finished or failed yet:
    /// "0%" on a brand-new task would read as "everything failed".
    #[must_use]
    pub fn success_rate(&self) -> Option<u8> {
        (self.decided_runs > 0).then_some(self.success_rate_pct)
    }
}

/// Window drawn on the swimlane graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimelineRange {
    #[default]
    Hours24,
    Days7,
    Days30,
}

impl TimelineRange {
    pub const ALL: [Self; 3] = [Self::Hours24, Self::Days7, Self::Days30];

    pub fn label(self) -> &'static str {
        match self {
            Self::Hours24 => "24 hours",
            Self::Days7 => "7 days",
            Self::Days30 => "30 days",
        }
    }

    pub fn duration_ms(self) -> i64 {
        match self {
            Self::Hours24 => 24 * HOUR_MS,
            Self::Days7 => 7 * DAY_MS,
            Self::Days30 => 30 * DAY_MS,
        }
    }
}

/// One painted mark on the swimlane graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineMark {
    pub schedule_id: String,
    pub schedule_name: String,
    pub at: Timestamp,
    pub kind: TimelineMarkKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineMarkKind {
    Succeeded,
    Failed,
    Skipped,
    InFlight,
    Next,
}

/// A due job the runtime should send through the chat path, or transmit as a
/// confirmed timed text when [`Self::send`] is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueFire {
    pub schedule_id: String,
    pub name: String,
    pub prompt: String,
    pub session_id: String,
    pub send: Option<ScheduledSend>,
    pub research: Option<ResearchSend>,
}

/// Result of [`tick`]: due Active jobs to fire, plus skipped overlapping ones.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TickEffect {
    pub fire: Vec<DueFire>,
    pub skipped: Vec<String>,
    /// Session ids of runs closed as failed because they never reported an end.
    pub timed_out: Vec<String>,
    /// Ids of message tasks whose time passed too long ago to send now.
    pub too_late: Vec<String>,
}

impl TickEffect {
    /// Whether the tick changed the book, so the caller must save and publish it.
    pub fn changed(&self) -> bool {
        !(self.fire.is_empty()
            && self.skipped.is_empty()
            && self.timed_out.is_empty()
            && self.too_late.is_empty())
    }
}

/// UI → runtime schedule requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleCommand {
    Load,
    Create {
        name: String,
        cadence: String,
        prompt: String,
        send: Option<ScheduledSend>,
    },
    /// Search when the job fires, then send one short summary to one group.
    CreateResearch {
        name: String,
        cadence: String,
        prompt: String,
        request: ResearchRequest,
    },
    Pause {
        id: String,
    },
    Resume {
        id: String,
    },
    Delete {
        id: String,
    },
    /// `session_id` is `Some` when the UI already dispatched [`crate::Command::RunPrompt`].
    RunNow {
        id: String,
        session_id: Option<String>,
    },
    Tick {
        now: Timestamp,
    },
    /// Runtime-only: close an in-flight run after a timed send finishes.
    FinishRun {
        session_id: String,
        succeeded: bool,
        error: Option<String>,
    },
}

/// Runtime → UI schedule notifications.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleEvent {
    /// A specific creation was persisted; list refreshes alone are not save acknowledgements.
    Created {
        schedule: Box<ScheduleItem>,
    },
    Snapshot {
        schedules: Vec<ScheduleItem>,
        runs: Vec<ScheduleRun>,
        /// The zone tasks run in: this computer's, as the runtime found it.
        /// The page shows times and checks a one-off in it, never a guess.
        zone: LocalZone,
    },
    Fired {
        schedule_id: String,
        session_id: String,
        name: String,
    },
    RunRecorded {
        run: ScheduleRun,
    },
    Error(String),
}

/// Persistence handed in by the composition root. Calls run on a blocking worker.
pub trait ScheduleStore: Send + Sync + std::fmt::Debug {
    fn load(&self) -> Result<ScheduleBook, ScheduleError>;
    fn save(&self, book: &ScheduleBook) -> Result<(), ScheduleError>;
}

/// Store or parse failure shown in plain words.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ScheduleError(pub String);

/// A new workspace starts with no schedules.
pub fn default_schedules() -> Vec<ScheduleItem> {
    Vec::new()
}

/// Parses plain-words cadence. Empty or `"daily"` means every day at 9:00.
/// Delay phrases (`"in 1 minute"`, `"just once"`) and dated phrases
/// (`"tomorrow at 9"`, `"tonight"`, `"next Friday at 4pm"`) are a single fire,
/// never a repeat. `now` and the person's zone place the dated ones on the clock.
///
/// Wording Sovra cannot honour (`"every 30 minutes"`, `"monthly"`, `"weekly"`
/// with no day) is refused in plain words rather than guessed as every day at
/// 9:00, because a wrong guess silently runs the task at the wrong time.
pub fn parse_cadence(
    input: &str,
    now: Timestamp,
    zone: &LocalZone,
) -> Result<ScheduleCadence, ScheduleError> {
    let raw = input.trim();
    if raw.is_empty() {
        return Ok(ScheduleCadence::Daily { hour: 9, minute: 0 });
    }
    let words = cadence_words(raw);
    let compact = words.join(" ");
    if compact.is_empty() {
        return Ok(ScheduleCadence::Daily { hour: 9, minute: 0 });
    }

    if let Some(once) = parse_once_cadence(&compact) {
        return Ok(once);
    }
    if let Some(reason) = unsupported_days(&words) {
        return Err(ScheduleError(reason.to_owned()));
    }
    if let Some(once) = parse_dated_once(&words, now, zone)? {
        return Ok(once);
    }
    if let Some(hours) = parse_every_hours(&words) {
        return Ok(ScheduleCadence::EveryHours {
            hours: hours.clamp(1, 168),
        });
    }
    if let Some(reason) = unsupported_repeat(&words) {
        return Err(ScheduleError(reason.to_owned()));
    }
    let clock = parse_clock(&words);
    let weekday = parse_weekday(&words);
    let weekdays = words.iter().any(|word| {
        matches!(
            word.as_str(),
            "weekday" | "weekdays" | "workday" | "workdays"
        )
    });
    let daily = words
        .iter()
        .any(|word| matches!(word.as_str(), "daily" | "day" | "everyday" | "nightly"));
    if clock.is_none() && weekday.is_none() && !weekdays && !daily {
        return Err(ScheduleError(NOT_UNDERSTOOD.to_owned()));
    }
    let (hour, minute) = clock.unwrap_or((9, 0));
    if let Some(weekday) = weekday {
        return Ok(ScheduleCadence::Weekly {
            weekday,
            hour,
            minute,
        });
    }
    if weekdays {
        return Ok(ScheduleCadence::Weekdays { hour, minute });
    }
    Ok(ScheduleCadence::Daily { hour, minute })
}

const NOT_UNDERSTOOD: &str = "Sovra didn't understand when to run that. Try \"every day at 9\", \
     \"weekdays at 8:30\", \"Fridays at 4pm\", \"every 4 hours\", \"tomorrow at 9\" or \"in 10 minutes\".";

/// Next instant for `cadence` after `from`, by the rules of `zone`.
///
/// Repeating clock-time cadences are strictly after `from`. A delay one-shot
/// is `from` plus its delay (`0` means due at `from`); a dated one is its time.
pub fn next_run_after(cadence: ScheduleCadence, zone: &LocalZone, from: Timestamp) -> Timestamp {
    match cadence {
        ScheduleCadence::EveryHours { hours } => {
            let step = i64::from(hours.max(1)) * HOUR_MS;
            Timestamp(from.0.saturating_add(step))
        }
        ScheduleCadence::Once { delay_ms } => Timestamp(from.0.saturating_add(delay_ms.max(0))),
        ScheduleCadence::Daily { .. }
        | ScheduleCadence::Weekdays { .. }
        | ScheduleCadence::Weekly { .. }
        | ScheduleCadence::OnceAt { .. } => {
            next_on_clock(cadence, zone, from, None).map_or(from, |(_, at)| at)
        }
    }
}

/// The next run of a clock-time cadence as a time on the clock and the instant
/// it happens, strictly after `from` and after `not_before` (the run that just
/// fired, so a time that happens twice in a fall-back hour runs once). `None`
/// for delays and "every N hours", which are instants.
fn next_on_clock(
    cadence: ScheduleCadence,
    zone: &LocalZone,
    from: Timestamp,
    not_before: Option<LocalTime>,
) -> Option<(LocalTime, Timestamp)> {
    let (hour, minute, weekday, weekdays_only) = match cadence {
        ScheduleCadence::Daily { hour, minute } => (hour, minute, None, false),
        ScheduleCadence::Weekdays { hour, minute } => (hour, minute, None, true),
        ScheduleCadence::Weekly {
            weekday,
            hour,
            minute,
        } => (hour, minute, Some(weekday), false),
        ScheduleCadence::OnceAt { at } => return Some((at, zone.instant(at))),
        ScheduleCadence::EveryHours { .. } | ScheduleCadence::Once { .. } => return None,
    };
    let mut after = zone.local(from);
    if let Some(fired) = not_before {
        after = after.max(fired);
    }
    // A clock time inside a fold maps to its first instant, which can already
    // be behind `from`; the next day's is not. A few steps always suffice.
    let mut next = next_local(after, hour, minute, weekday, weekdays_only);
    for _ in 0..4 {
        let at = zone.instant(next);
        if at.0 > from.0 {
            return Some((next, at));
        }
        next = next_local(next, hour, minute, weekday, weekdays_only);
    }
    Some((next, zone.instant(next)))
}

/// The days on `zone`'s clock that task `id` ran for by its schedule: the
/// day each run was due, so a catch-up counts for the day it missed. A
/// "run now", a skipped turn and a message too late to send do not count.
fn ran_on(runs: &[ScheduleRun], id: &str, zone: &LocalZone) -> BTreeSet<i64> {
    let scheduled = format!("{id}-at-");
    runs.iter()
        .filter(|run| run.schedule_id == id && run.session_id.starts_with(&scheduled))
        .map(|run| zone.local(run.planned_at.unwrap_or(run.started_at)).days)
        .collect()
}

/// Like [`next_on_clock`], but never on a day in `ran_on`, so a task does not
/// run twice for one day on the person's clock (after a move, or a catch-up).
fn next_on_a_new_day(
    cadence: ScheduleCadence,
    zone: &LocalZone,
    from: Timestamp,
    not_before: Option<LocalTime>,
    ran_on: &BTreeSet<i64>,
) -> Option<(LocalTime, Timestamp)> {
    let mut next = next_on_clock(cadence, zone, from, not_before);
    // At most one skipped day per day that ran.
    for _ in 0..=ran_on.len() {
        match next {
            Some((local, at)) if ran_on.contains(&local.days) => {
                next = next_on_clock(cadence, zone, at, Some(local));
            }
            _ => break,
        }
    }
    next
}

/// Plans the next run of `item` after `now`: a clock-time task gets its next
/// time on the clock and the instant `zone` puts it at, never on a day in
/// `ran_on`.
fn plan_next(item: &mut ScheduleItem, zone: &LocalZone, now: Timestamp, ran_on: &BTreeSet<i64>) {
    if let Some((due, at)) = next_on_a_new_day(item.cadence, zone, now, item.due_local, ran_on) {
        item.due_local = Some(due);
        item.next_run_at = at;
    } else {
        item.due_local = None;
        item.next_run_at = next_run_after(item.cadence, zone, now);
    }
    item.tz_offset_minutes = zone.offset_minutes_at(item.next_run_at);
}

/// Fires due **Active** jobs, skips overlapping in-flight work, ignores **Paused**.
pub fn tick(book: &mut ScheduleBook, now: Timestamp, zone: &LocalZone) -> TickEffect {
    let mut effect = TickEffect {
        timed_out: close_overdue_runs(book, now),
        ..TickEffect::default()
    };
    let due: Vec<String> = book
        .schedules
        .iter()
        .filter(|item| item.status == ScheduleStatus::Active && item.next_run_at.0 <= now.0)
        .map(|item| item.id.clone())
        .collect();
    for id in due {
        if book.in_flight(&id) {
            let run_id = book.alloc_id("sched-run");
            book.push_run(ScheduleRun {
                id: run_id,
                schedule_id: id.clone(),
                session_id: String::new(),
                started_at: now,
                finished_at: Some(now),
                outcome: Some(RunOutcome::Skipped),
                error: None,
                planned_at: None,
            });
            let ran = ran_on(&book.runs, &id, zone);
            if let Some(item) = book.schedules.iter_mut().find(|item| item.id == id) {
                follow_on_after_run(item, zone, now, &ran);
            }
            effect.skipped.push(id);
            continue;
        }
        let Some(item) = book.schedules.iter().find(|item| item.id == id).cloned() else {
            continue;
        };
        if (item.send.is_some() || item.research.is_some())
            && now.0 - item.next_run_at.0 > MESSAGE_GRACE_MS
        {
            let run_id = book.alloc_id("sched-run");
            book.push_run(ScheduleRun {
                id: run_id,
                schedule_id: id.clone(),
                session_id: String::new(),
                started_at: now,
                finished_at: Some(now),
                outcome: Some(RunOutcome::Failed),
                error: Some(TOO_LATE_REASON.to_owned()),
                planned_at: None,
            });
            let ran = ran_on(&book.runs, &id, zone);
            if let Some(item) = book.schedules.iter_mut().find(|item| item.id == id) {
                follow_on_after_run(item, zone, now, &ran);
            }
            effect.too_late.push(id);
            continue;
        }
        let session_id = format!("{}-at-{}", item.id, now.0);
        let fire = due_fire(&item, session_id.clone());
        let run_id = book.alloc_id("sched-run");
        // This run counts too, for the day it was due: a catch-up is the
        // missed day's run, so the day it fires on still gets its own.
        let mut ran = ran_on(&book.runs, &id, zone);
        ran.insert(zone.local(item.next_run_at).days);
        if let Some(item) = book.schedules.iter_mut().find(|item| item.id == id) {
            follow_on_after_run(item, zone, now, &ran);
        }
        book.push_run(ScheduleRun {
            id: run_id,
            schedule_id: item.id,
            session_id,
            started_at: now,
            finished_at: None,
            outcome: None,
            error: None,
            planned_at: Some(item.next_run_at),
        });
        effect.fire.push(fire);
    }
    effect
}

/// The most saved tasks a book holds. Every task is a timer the worker walks,
/// and a helper can add them, so the list is bounded for both paths.
pub const MAX_SCHEDULES: usize = 100;
/// Longest task name, in characters.
pub const MAX_SCHEDULE_NAME_CHARS: usize = 120;
/// Longest task instruction, in characters. It is sent to the AI on every run.
pub const MAX_SCHEDULE_PROMPT_CHARS: usize = 4_000;

/// The checks every new task passes, whoever made it: the page or a helper.
fn check_new_task(book: &ScheduleBook, name: &str, prompt: &str) -> Result<(), ScheduleError> {
    if name.is_empty() || prompt.is_empty() {
        return Err(ScheduleError(
            "Give the task a name and say what Sovra should do.".into(),
        ));
    }
    if name.chars().count() > MAX_SCHEDULE_NAME_CHARS {
        return Err(ScheduleError(format!(
            "That name is too long. Keep it under {MAX_SCHEDULE_NAME_CHARS} characters."
        )));
    }
    if prompt.chars().count() > MAX_SCHEDULE_PROMPT_CHARS {
        return Err(ScheduleError(format!(
            "That instruction is too long. Keep it under {MAX_SCHEDULE_PROMPT_CHARS} characters."
        )));
    }
    if book.schedules.len() >= MAX_SCHEDULES {
        return Err(ScheduleError(format!(
            "You already have {MAX_SCHEDULES} tasks. Delete one you no longer need first."
        )));
    }
    Ok(())
}

/// Whether a helper may switch task `id` back on by itself. A task that sends
/// a message was paused by the person; only they turn it on again, from
/// Schedules. An unknown id is left to [`resume_in_book`] to report.
pub fn check_helper_may_resume(book: &ScheduleBook, id: &str) -> Result<(), ScheduleError> {
    let sends = book
        .schedules
        .iter()
        .any(|item| item.id == id && (item.send.is_some() || item.research.is_some()));
    if sends {
        return Err(ScheduleError(
            "This task sends a message, so only the person can switch it back on, from Schedules."
                .into(),
        ));
    }
    Ok(())
}

/// Adds a schedule. Empty name or prompt is rejected. A timed send must name
/// a recipient and have sendable text.
pub fn create_in_book(
    book: &mut ScheduleBook,
    name: &str,
    cadence: &str,
    prompt: &str,
    send: Option<ScheduledSend>,
    now: Timestamp,
    zone: &LocalZone,
) -> Result<ScheduleItem, ScheduleError> {
    let name = name.trim();
    let prompt = prompt.trim();
    check_new_task(book, name, prompt)?;
    let send = match send {
        Some(send) => Some(validated_send(send)?),
        None => None,
    };
    let cadence = parse_cadence(cadence, now, zone)?;
    let id = book.alloc_id("sched");
    let mut item = ScheduleItem {
        id,
        name: name.to_owned(),
        cadence,
        prompt: prompt.to_owned(),
        send,
        research: None,
        status: ScheduleStatus::Active,
        created_at: now,
        next_run_at: now,
        tz_offset_minutes: 0,
        due_local: None,
    };
    plan_next(&mut item, zone, now, &BTreeSet::new());
    book.schedules.push(item.clone());
    Ok(item)
}

/// Saves a search-then-send job. A unique group name or exact group id is stored
/// as that group's id. Nothing is transmitted here.
#[expect(
    clippy::too_many_arguments,
    reason = "same fields as create_in_book, plus the stored groups used to bind one recipient"
)]
pub fn create_research_in_book(
    book: &mut ScheduleBook,
    name: &str,
    cadence: &str,
    prompt: &str,
    request: ResearchRequest,
    groups: &[SyncedGroup],
    now: Timestamp,
    zone: &LocalZone,
) -> Result<ScheduleItem, ScheduleError> {
    let ResearchRequest {
        channel,
        recipient,
        query,
    } = request;
    let name = name.trim();
    let prompt = prompt.trim();
    check_new_task(book, name, prompt)?;
    let query = query.trim();
    if query.is_empty() {
        return Err(ScheduleError("Say what to search for.".into()));
    }
    let recipient = crate::communications::resolve_scheduled_group(groups, channel, &recipient)
        .map_err(|error| ScheduleError(error.to_string()))?;
    let cadence = parse_cadence(cadence, now, zone)?;
    let id = book.alloc_id("sched");
    let mut item = ScheduleItem {
        id,
        name: name.to_owned(),
        cadence,
        prompt: prompt.to_owned(),
        send: None,
        research: Some(ResearchSend {
            channel,
            recipient,
            query: query.to_owned(),
        }),
        status: ScheduleStatus::Active,
        created_at: now,
        next_run_at: now,
        tz_offset_minutes: 0,
        due_local: None,
    };
    plan_next(&mut item, zone, now, &BTreeSet::new());
    book.schedules.push(item.clone());
    Ok(item)
}

pub fn pause_in_book(book: &mut ScheduleBook, id: &str) -> Result<(), ScheduleError> {
    let item = book
        .schedules
        .iter_mut()
        .find(|item| item.id == id)
        .ok_or_else(|| ScheduleError("That repeating task is no longer here.".into()))?;
    item.status = ScheduleStatus::Paused;
    Ok(())
}

pub fn resume_in_book(
    book: &mut ScheduleBook,
    id: &str,
    now: Timestamp,
    zone: &LocalZone,
) -> Result<(), ScheduleError> {
    let item = book
        .schedules
        .iter_mut()
        .find(|item| item.id == id)
        .ok_or_else(|| ScheduleError("That repeating task is no longer here.".into()))?;
    if item.cadence.is_one_shot() {
        // A one-off that already went out is finished: switching it on again
        // would send its message a second time. One whose run failed, or that
        // was only tried in chat, can still be switched on.
        let (at, run_now) = (format!("{id}-at-"), format!("{id}-now-"));
        let already_ran = book.runs.iter().any(|run| {
            run.schedule_id == id
                && (run.session_id.starts_with(&at) || run.session_id.starts_with(&run_now))
                && (run.finished_at.is_none() || run.outcome == Some(RunOutcome::Succeeded))
        });
        if already_ran {
            return Err(ScheduleError(
                "This one-time task has already run. Make a new task to run it again.".into(),
            ));
        }
    }
    let waiting = item.status == ScheduleStatus::Paused
        && matches!(item.cadence, ScheduleCadence::Once { .. })
        && item.next_run_at.0 > now.0;
    item.status = ScheduleStatus::Active;
    if waiting {
        // "In 3 hours" paused and switched back on keeps the moment it was
        // set for; counting the delay again from now would run it late.
        return Ok(());
    }
    plan_next(item, zone, now, &BTreeSet::new());
    // A dated one-off resumed after its time runs soon, not as "too late".
    if item.next_run_at.0 < now.0 {
        item.next_run_at = now;
    }
    Ok(())
}

pub fn delete_in_book(book: &mut ScheduleBook, id: &str) -> bool {
    let before = book.schedules.len();
    book.schedules.retain(|item| item.id != id);
    book.schedules.len() < before
}

/// Records a user or helper "run now". Returns a fire when the runtime should dispatch.
pub fn run_now_in_book(
    book: &mut ScheduleBook,
    id: &str,
    session_id: Option<String>,
    now: Timestamp,
) -> Result<Option<DueFire>, ScheduleError> {
    let item = book
        .schedules
        .iter()
        .find(|item| item.id == id)
        .cloned()
        .ok_or_else(|| ScheduleError("That repeating task is no longer here.".into()))?;
    if book.in_flight(&item.id) {
        return Ok(None);
    }
    let dispatch = session_id.is_none();
    let session_id = session_id.unwrap_or_else(|| format!("{}-now-{}", item.id, now.0));
    let fire = due_fire(&item, session_id.clone());
    let run_id = book.alloc_id("sched-run");
    book.push_run(ScheduleRun {
        id: run_id,
        schedule_id: item.id.clone(),
        session_id,
        started_at: now,
        finished_at: None,
        outcome: None,
        error: None,
        planned_at: None,
    });
    // Trying a message or search task in chat only asks the AI about it:
    // nothing is sent, so the one-off must still go out at its time.
    let only_tried_in_chat = !dispatch && (item.send.is_some() || item.research.is_some());
    if item.cadence.is_one_shot()
        && !only_tried_in_chat
        && let Some(stored) = book.schedules.iter_mut().find(|row| row.id == item.id)
    {
        stored.status = ScheduleStatus::Paused;
    }
    if dispatch { Ok(Some(fire)) } else { Ok(None) }
}

/// The text a due task sends. A task that starts with a skill (`/name …`) is
/// sent as written, because a skill is only recognised at the very start of a
/// message; any other task carries its name so the reply says what ran.
pub fn fire_prompt(name: &str, prompt: &str) -> String {
    let prompt = prompt.trim_start();
    if prompt.starts_with('/') {
        prompt.to_owned()
    } else {
        format!("[Schedule: {name}] {prompt}")
    }
}

/// Refuses, before anything is saved, a task whose skill could never run by
/// itself: an unknown or switched-off skill, one missing its details, or one
/// that only opens a page. Tasks that start with no skill always pass.
pub fn check_scheduled_skill(
    catalog: &crate::skills::SkillCatalog,
    prompt: &str,
) -> Result<(), ScheduleError> {
    match catalog.resolve(prompt) {
        Ok(None) => Ok(()),
        // `/team` hands the request to the person's helpers, as it does in chat.
        Ok(Some(_)) if crate::teams::strip_team_command(prompt).is_some_and(str::is_empty) => {
            Err(ScheduleError(
                "Say what your team should do after /team, like /team plan this week's meals."
                    .into(),
            ))
        }
        Ok(Some(_)) if crate::teams::strip_team_command(prompt).is_some() => Ok(()),
        Ok(Some(invocation)) => match invocation.skill.kind {
            crate::skills::SkillKind::Procedure => Ok(()),
            crate::skills::SkillKind::Action(_) => Err(ScheduleError(format!(
                "/{} opens a page in Sovra, so it cannot run by itself. Write what you want done in plain words, or start with a skill that does the work.",
                invocation.skill.name
            ))),
        },
        Err(error) => Err(ScheduleError(format!(
            "This task starts with a skill Sovra cannot run. {error}"
        ))),
    }
}

fn due_fire(item: &ScheduleItem, session_id: String) -> DueFire {
    DueFire {
        schedule_id: item.id.clone(),
        name: item.name.clone(),
        prompt: fire_prompt(&item.name, &item.prompt),
        session_id,
        send: item.send.clone(),
        research: item.research.clone(),
    }
}

/// A short note that contains the search findings and fits in one message.
/// An empty result is refused so a due run does not send a blank text.
pub fn research_digest(query: &str, ranked: &RankedSearch) -> Result<String, String> {
    if ranked.hits.is_empty() {
        return Err("The search didn't find anything to send.".into());
    }
    let mut lines = Vec::new();
    let heading = plain_line(query);
    if !heading.is_empty() {
        lines.push(heading);
    }
    let mut wrote_finding = false;
    for hit in ranked.hits.iter().take(5) {
        let title = plain_line(&hit.title);
        let snippet = plain_line(&hit.snippet);
        let url = plain_line(&hit.url);
        if title.is_empty() && snippet.is_empty() {
            continue;
        }
        wrote_finding = true;
        if !title.is_empty() {
            lines.push(format!("- {title}"));
        }
        if !snippet.is_empty() {
            lines.push(snippet);
        }
        if !url.is_empty() {
            lines.push(url);
        }
    }
    if !wrote_finding {
        return Err("The search didn't find anything to send.".into());
    }
    let mut text = lines.join("\n");
    if text.chars().count() > crate::communications::MAX_MESSAGE_CHARS {
        text = text
            .chars()
            .take(crate::communications::MAX_MESSAGE_CHARS)
            .collect();
    }
    validate_message(&text).map_err(|error| error.to_string())?;
    Ok(text)
}

fn plain_line(value: &str) -> String {
    value
        .chars()
        .filter(|c| *c != '\0')
        .collect::<String>()
        .trim()
        .to_owned()
}

fn validated_send(send: ScheduledSend) -> Result<ScheduledSend, ScheduleError> {
    let recipient = send.recipient.trim();
    if recipient.is_empty() {
        return Err(ScheduleError(
            "Say who the timed message should go to.".into(),
        ));
    }
    concrete_scheduled_recipient(send.channel, recipient)
        .map_err(|error| ScheduleError(error.to_string()))?;
    validate_message(&send.text).map_err(|error| ScheduleError(error.to_string()))?;
    Ok(ScheduledSend {
        channel: send.channel,
        recipient: recipient.to_owned(),
        text: send.text,
    })
}

/// One-shots pause after they fire so a later tick cannot run them again.
/// The next run of a repeating task avoids every day in `ran_on`.
fn follow_on_after_run(
    item: &mut ScheduleItem,
    zone: &LocalZone,
    now: Timestamp,
    ran_on: &BTreeSet<i64>,
) {
    if item.cadence.is_one_shot() {
        item.status = ScheduleStatus::Paused;
        return;
    }
    if let ScheduleCadence::EveryHours { hours } = item.cadence {
        // Step from when the run was due, not from when the tick noticed it:
        // counting from the tick slid "every hour" later with each run. Slots
        // missed while closed are skipped, not run one after another.
        let step = i64::from(hours.max(1)) * HOUR_MS;
        let late = now.0.saturating_sub(item.next_run_at.0).max(0);
        item.next_run_at = Timestamp(
            item.next_run_at
                .0
                .saturating_add((late / step + 1).saturating_mul(step)),
        );
        item.due_local = None;
        item.tz_offset_minutes = zone.offset_minutes_at(item.next_run_at);
        return;
    }
    plan_next(item, zone, now, ran_on);
}

/// Marks unfinished runs as failed so a later tick can fire. Returns whether any changed.
/// Called at startup: nothing from an earlier session can still report an end.
pub fn fail_stale_runs(book: &mut ScheduleBook, now: Timestamp) -> bool {
    let mut changed = false;
    for run in &mut book.runs {
        if run.finished_at.is_none() {
            run.finished_at = Some(now);
            run.outcome = Some(RunOutcome::Failed);
            run.error = Some(CLOSED_REASON.to_owned());
            changed = true;
        }
    }
    changed
}

/// Closes chat-prompt runs open longer than [`MAX_RUN_MS`]. A lost end signal
/// would otherwise mark every later run of that task as skipped until a restart.
///
/// Message and search-note runs are left open: closing a run does not stop its
/// work, so the next fire could send the same message a second time. Those
/// runs always report their end through the messaging path.
fn close_overdue_runs(book: &mut ScheduleBook, now: Timestamp) -> Vec<String> {
    let sends: std::collections::HashSet<&str> = book
        .schedules
        .iter()
        .filter(|item| item.send.is_some() || item.research.is_some())
        .map(|item| item.id.as_str())
        .collect();
    let mut closed = Vec::new();
    for run in &mut book.runs {
        if run.finished_at.is_none()
            && !sends.contains(run.schedule_id.as_str())
            && now.0.saturating_sub(run.started_at.0) >= MAX_RUN_MS
        {
            run.finished_at = Some(now);
            run.outcome = Some(RunOutcome::Failed);
            run.error = Some(OVERDUE_REASON.to_owned());
            closed.push(run.session_id.clone());
        }
    }
    closed
}

/// Returns whether a matching in-flight run was closed.
pub fn complete_run(
    book: &mut ScheduleBook,
    session_id: &str,
    succeeded: bool,
    error: Option<String>,
    now: Timestamp,
) -> bool {
    if let Some(run) = book
        .runs
        .iter_mut()
        .rev()
        .find(|run| run.session_id == session_id && run.finished_at.is_none())
    {
        run.finished_at = Some(now);
        run.outcome = Some(if succeeded {
            RunOutcome::Succeeded
        } else {
            RunOutcome::Failed
        });
        run.error = if succeeded {
            None
        } else {
            error
                .map(|reason| reason.trim().to_owned())
                .filter(|reason| !reason.is_empty())
        };
        true
    } else {
        false
    }
}

pub fn compute_stats(book: &ScheduleBook, now: Timestamp, zone: &LocalZone) -> ScheduleStats {
    compute_stats_for(&book.schedules, &book.runs, now, zone)
}

/// [`compute_stats`] over borrowed lists, so a page that redraws often does
/// not have to build a book first.
pub fn compute_stats_for(
    schedules: &[ScheduleItem],
    runs: &[ScheduleRun],
    now: Timestamp,
    zone: &LocalZone,
) -> ScheduleStats {
    let total_schedules = schedules.len();
    let active_schedules = schedules
        .iter()
        .filter(|item| item.status == ScheduleStatus::Active)
        .count();
    let today = zone.local(now).days;
    let month_ago = Timestamp(now.0.saturating_sub(30 * DAY_MS));
    let runs_today = u32::try_from(
        runs.iter()
            .filter(|run| zone.local(run.started_at).days == today)
            .count(),
    )
    .unwrap_or(u32::MAX);
    let window: Vec<_> = runs
        .iter()
        .filter(|run| run.started_at.0 >= month_ago.0)
        .filter_map(|run| run.outcome)
        .collect();
    let succeeded = window
        .iter()
        .filter(|outcome| **outcome == RunOutcome::Succeeded)
        .count();
    let decided = window
        .iter()
        .filter(|outcome| matches!(**outcome, RunOutcome::Succeeded | RunOutcome::Failed))
        .count();
    let success_rate_pct = u8::try_from(
        succeeded
            .saturating_mul(100)
            .checked_div(decided)
            .unwrap_or(0),
    )
    .unwrap_or(0);
    ScheduleStats {
        total_schedules,
        active_schedules,
        runs_today,
        success_rate_pct,
        decided_runs: u32::try_from(decided).unwrap_or(u32::MAX),
    }
}

pub fn timeline_marks(
    book: &ScheduleBook,
    now: Timestamp,
    range: TimelineRange,
) -> Vec<TimelineMark> {
    lane_marks(&book.schedules, &book.runs, now, range)
        .into_iter()
        .filter_map(|mark| {
            let item = book.schedules.get(mark.lane)?;
            Some(TimelineMark {
                schedule_id: item.id.clone(),
                schedule_name: item.name.clone(),
                at: mark.at,
                kind: mark.kind,
            })
        })
        .collect()
}

/// One mark on the swimlane graph, placed by row: `lane` is the task's index
/// in the list the marks were made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneMark {
    pub lane: usize,
    pub at: Timestamp,
    pub kind: TimelineMarkKind,
}

/// [`timeline_marks`] over borrowed lists, with each mark's row instead of a
/// copy of the task's id and name: the page redraws this on each render.
pub fn lane_marks(
    schedules: &[ScheduleItem],
    runs: &[ScheduleRun],
    now: Timestamp,
    range: TimelineRange,
) -> Vec<LaneMark> {
    let span = range.duration_ms();
    let start = Timestamp(now.0.saturating_sub(span));
    let end = Timestamp(now.0.saturating_add(span));
    // One lookup table instead of a scan of every task per run. The first row
    // wins for a repeated id, as a search from the top would.
    let mut by_id: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::with_capacity(schedules.len());
    for (lane, item) in schedules.iter().enumerate() {
        by_id.entry(item.id.as_str()).or_insert(lane);
    }
    let mut marks = Vec::with_capacity(runs.len() + schedules.len());
    for run in runs {
        if run.started_at.0 < start.0 || run.started_at.0 > end.0 {
            continue;
        }
        let Some(lane) = by_id.get(run.schedule_id.as_str()).copied() else {
            continue;
        };
        let kind = match run.outcome {
            Some(RunOutcome::Succeeded) => TimelineMarkKind::Succeeded,
            Some(RunOutcome::Failed) => TimelineMarkKind::Failed,
            Some(RunOutcome::Skipped) => TimelineMarkKind::Skipped,
            None => TimelineMarkKind::InFlight,
        };
        marks.push(LaneMark {
            lane,
            at: run.started_at,
            kind,
        });
    }
    for (lane, item) in schedules.iter().enumerate() {
        if item.status == ScheduleStatus::Paused {
            continue;
        }
        if item.next_run_at.0 >= start.0 && item.next_run_at.0 <= end.0 {
            marks.push(LaneMark {
                // Same row as this task's runs, also for a repeated id.
                lane: by_id.get(item.id.as_str()).copied().unwrap_or(lane),
                at: item.next_run_at,
                kind: TimelineMarkKind::Next,
            });
        }
    }
    marks
}

/// The newest recorded run of every task, by task id, in one pass.
pub fn latest_runs(runs: &[ScheduleRun]) -> std::collections::HashMap<&str, &ScheduleRun> {
    let mut latest = std::collections::HashMap::new();
    for run in runs {
        // Runs are kept oldest first, so a later one replaces an earlier one.
        latest.insert(run.schedule_id.as_str(), run);
    }
    latest
}

pub fn snapshot_event(book: &ScheduleBook, zone: &LocalZone) -> ScheduleEvent {
    ScheduleEvent::Snapshot {
        schedules: book.schedules.clone(),
        runs: book.runs.clone(),
        zone: zone.clone(),
    }
}

fn clock(hour: u8, minute: u8) -> String {
    format!("{hour}:{minute:02}")
}

/// Lower-case words with punctuation, zone names and "o'clock" removed, and a
/// detached "pm"/"p.m." joined to its number so "9 pm" and "9.30 pm" read as p.m.
fn cadence_words(raw: &str) -> Vec<String> {
    let lowered = raw.to_lowercase().replace(['·', ',', ';', '!', '?'], " ");
    let mut words: Vec<String> = Vec::new();
    for word in lowered.split_whitespace() {
        let word = word.trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | ')'));
        if word.is_empty() || matches!(word, "gst" | "utc" | "gmt" | "o'clock" | "oclock") {
            continue;
        }
        let bare = word.replace('.', "");
        // "9:30 pm" and "9.30 pm" are both times; the dot is how many people
        // outside the US write one.
        if matches!(bare.as_str(), "am" | "pm")
            && let Some(previous) = words.last_mut()
            && previous
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b':' || byte == b'.')
            && previous.bytes().any(|byte| byte.is_ascii_digit())
        {
            previous.push_str(&bare);
            continue;
        }
        // "9:30." at the end of a sentence still means 9:30.
        let word = word.strip_suffix('.').unwrap_or(word);
        words.push(word.to_owned());
    }
    words
}

/// "today at 5pm", "tonight", "tomorrow morning", "next Friday at 4pm", "on
/// 25 Dec at 9": one fire at that time on the clock, kept as that time so the
/// zone's rules place it. A time that has already passed is refused rather
/// than silently moved to another day.
fn parse_dated_once(
    words: &[String],
    now: Timestamp,
    zone: &LocalZone,
) -> Result<Option<ScheduleCadence>, ScheduleError> {
    let has = |wanted: &str| words.iter().any(|word| word == wanted);
    if has("every") || has("each") {
        return Ok(None);
    }
    let today = zone.local(now).days;
    // "this evening" is today's evening, not every evening.
    let this_part_of_day = has("this")
        && ["morning", "afternoon", "evening", "night"]
            .iter()
            .any(|part| has(part));
    let at = if has("tomorrow") || has("tonight") || has("today") || this_part_of_day {
        let day = if has("tomorrow") { today + 1 } else { today };
        let Some((hour, minute)) = parse_clock(words) else {
            if has("today") {
                return Err(ScheduleError(
                    "Say what time today, for example \"today at 5pm\".".into(),
                ));
            }
            // "tomorrow" alone means tomorrow morning.
            return Ok(Some(once_at(LocalTime::new(day, 9, 0), zone, now)?));
        };
        // "Tonight at 12" and "today at midnight" are the coming midnight, at
        // the end of the day named; the night's small hours belong to it too.
        let after_midnight =
            hour < 6 && (has("tonight") || has("night") || (has("today") && has("midnight")));
        let day = if after_midnight { day + 1 } else { day };
        LocalTime::new(day, hour, minute)
    } else if let Some((day, date_word)) = parse_calendar_date(words, today) {
        // The day of the month is not a clock time: "on 8 Dec at 9" is 9:00.
        let rest: Vec<String> = words
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != date_word)
            .map(|(_, word)| word.clone())
            .collect();
        let (hour, minute) = parse_clock(&rest).unwrap_or((9, 0));
        LocalTime::new(day, hour, minute)
    } else if has("next") || has("this") || has("coming") {
        let Some(weekday) = parse_weekday(words) else {
            return Ok(None);
        };
        let (hour, minute) = parse_clock(words).unwrap_or((9, 0));
        let weekly = ScheduleCadence::Weekly {
            weekday,
            hour,
            minute,
        };
        let Some((at, _)) = next_on_clock(weekly, zone, now, None) else {
            return Ok(None);
        };
        at
    } else {
        return Ok(None);
    };
    Ok(Some(once_at(at, zone, now)?))
}

fn once_at(
    at: LocalTime,
    zone: &LocalZone,
    now: Timestamp,
) -> Result<ScheduleCadence, ScheduleError> {
    if zone.instant(at).0 <= now.0 {
        return Err(ScheduleError(
            "That time has already passed. Pick a later time, or say \"tomorrow at …\".".into(),
        ));
    }
    Ok(ScheduleCadence::OnceAt { at })
}

/// "25 Dec", "Dec 25", "25th of December": the next such date from `today`
/// (this year, or next year once it has gone), and which word held the day.
fn parse_calendar_date(words: &[String], today: i64) -> Option<(i64, usize)> {
    for (index, word) in words.iter().enumerate() {
        let Some(month) = month_number(word) else {
            continue;
        };
        let before = index.checked_sub(1).and_then(|at| {
            // "25th of December" puts "of" between the two.
            let at = if words.get(at).is_some_and(|word| word == "of") {
                at.checked_sub(1)?
            } else {
                at
            };
            Some((at, day_of_month(words.get(at)?)?))
        });
        let after = words
            .get(index + 1)
            .and_then(|word| day_of_month(word))
            .map(|day| (index + 1, day));
        let Some((day_word, day)) = before.or(after) else {
            continue;
        };
        let (year, _, _) = civil_from_days(today);
        let this_year = days_from_civil(year, month, day);
        // 31 Apr would roll into May; that is not a date.
        if civil_from_days(this_year).1 != month {
            return None;
        }
        let days = if this_year < today {
            days_from_civil(year + 1, month, day)
        } else {
            this_year
        };
        return Some((days, day_word));
    }
    None
}

/// 1–12 for "dec", "dec." or "december".
fn month_number(word: &str) -> Option<i64> {
    const MONTHS: [(&str, &str); 12] = [
        ("jan", "january"),
        ("feb", "february"),
        ("mar", "march"),
        ("apr", "april"),
        ("may", "may"),
        ("jun", "june"),
        ("jul", "july"),
        ("aug", "august"),
        ("sep", "september"),
        ("oct", "october"),
        ("nov", "november"),
        ("dec", "december"),
    ];
    let word = word.trim_end_matches('.');
    MONTHS
        .iter()
        .position(|(short, long)| {
            word == *short || word == *long || (*short == "sep" && word == "sept")
        })
        .and_then(|index| i64::try_from(index + 1).ok())
}

/// 1–31 for "8", "8th" or "22nd".
fn day_of_month(word: &str) -> Option<i64> {
    let digits = word.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let day: i64 = digits.parse().ok()?;
    let suffix = word.get(digits.len()..)?;
    ((1..=31).contains(&day) && matches!(suffix, "" | "st" | "nd" | "rd" | "th")).then_some(day)
}

/// Several days, or every day but one, are not one task. Read loosely they
/// ran on the first day named, or only on the day left out, so they are refused.
fn unsupported_days(words: &[String]) -> Option<&'static str> {
    let follows = |first: &str, second: &str| {
        words
            .windows(2)
            .any(|pair| pair[0] == first && pair[1] == second)
    };
    if words
        .iter()
        .any(|word| matches!(word.as_str(), "except" | "excluding"))
        || follows("but", "not")
        || follows("other", "than")
        || follows("apart", "from")
    {
        return Some(
            "Sovra can't skip days. Try \"weekdays at 9\", or make one task for each day you \
             want, for example \"Mondays at 9\".",
        );
    }
    let mut days: Vec<Weekday> = Vec::new();
    for day in words.iter().filter_map(|word| weekday_name(word)) {
        if !days.contains(&day) {
            days.push(day);
        }
    }
    let weekdays = words.iter().any(|word| {
        matches!(
            word.as_str(),
            "weekday" | "weekdays" | "workday" | "workdays"
        )
    });
    if days.len() > 1 || (weekdays && !days.is_empty()) {
        return Some(
            "Sovra can run a task on one day of the week. Make one task for each day, for \
             example \"Mondays at 9\" and another for \"Fridays at 9\".",
        );
    }
    None
}

/// Repeats the cadence model cannot express. Each answer says what does work.
fn unsupported_repeat(words: &[String]) -> Option<&'static str> {
    let has = |wanted: &[&str]| words.iter().any(|word| wanted.contains(&word.as_str()));
    if has(&[
        "minute", "minutes", "min", "mins", "second", "seconds", "secs", "half",
    ]) {
        return Some(
            "Sovra can repeat a task every hour at most. Try \"every hour\", or \"in 30 minutes\" \
             for a single reminder.",
        );
    }
    if has(&[
        "month",
        "months",
        "monthly",
        "year",
        "years",
        "yearly",
        "annually",
        "annual",
        "fortnight",
        "fortnightly",
        "biweekly",
        "twice",
        "other",
        "days",
        "weeks",
    ]) {
        return Some(
            "Sovra can repeat a task every day, on weekdays, on one day of the week, or every few \
             hours. Try \"every day at 9\" or \"Mondays at 9\".",
        );
    }
    if has(&["weekend", "weekends"]) {
        return Some(
            "Make one task for Saturdays and another for Sundays, for example \"Saturdays at 10\".",
        );
    }
    if has(&["week", "weekly"]) && parse_weekday(words).is_none() {
        return Some("Say which day, for example \"Mondays at 9\".");
    }
    None
}

fn once_label(delay_ms: i64) -> String {
    if delay_ms < MINUTE_MS {
        "Once, soon".to_owned()
    } else if delay_ms == MINUTE_MS {
        "Once, in 1 minute".to_owned()
    } else if delay_ms % DAY_MS == 0 {
        let days = delay_ms / DAY_MS;
        if days == 1 {
            "Once, in 1 day".to_owned()
        } else {
            format!("Once, in {days} days")
        }
    } else if delay_ms % HOUR_MS == 0 {
        let hours = delay_ms / HOUR_MS;
        if hours == 1 {
            "Once, in 1 hour".to_owned()
        } else {
            format!("Once, in {hours} hours")
        }
    } else if delay_ms % MINUTE_MS == 0 && delay_ms < 2 * HOUR_MS {
        let minutes = delay_ms / MINUTE_MS;
        format!("Once, in {minutes} minutes")
    } else {
        // "Tomorrow at 9" is an uneven delay; the next-run time says when.
        "Once".to_owned()
    }
}

fn parse_once_cadence(s: &str) -> Option<ScheduleCadence> {
    if let Some(delay_ms) = parse_delay_ms(s) {
        return Some(ScheduleCadence::Once { delay_ms });
    }
    if is_once_phrase(s) {
        return Some(ScheduleCadence::Once { delay_ms: 0 });
    }
    None
}

fn is_once_phrase(s: &str) -> bool {
    matches!(
        s,
        "once"
            | "just once"
            | "only once"
            | "one time"
            | "one-shot"
            | "oneshot"
            | "one shot"
            | "once only"
            | "just the once"
            // The label of a soon one-shot, so a shared copy reads back.
            | "once soon"
            | "soon"
            | "now"
            | "right now"
            | "asap"
    )
}

fn parse_delay_ms(s: &str) -> Option<i64> {
    let tokens: Vec<&str> = s.split_whitespace().collect();
    for i in 0..tokens.len() {
        if tokens[i] == "in" || tokens[i] == "for" {
            let Some(&qty) = tokens.get(i + 1) else {
                continue;
            };
            let unit = tokens.get(i + 2).copied().unwrap_or("");
            if let Some(ms) = qty_unit_ms(qty, unit) {
                return Some(ms);
            }
        }
        if tokens.get(i + 2) == Some(&"from")
            && tokens.get(i + 3) == Some(&"now")
            && let Some(ms) = qty_unit_ms(tokens[i], tokens.get(i + 1).copied().unwrap_or(""))
        {
            return Some(ms);
        }
    }
    None
}

fn qty_unit_ms(qty: &str, unit: &str) -> Option<i64> {
    let n: i64 = match qty {
        "a" | "an" | "one" => 1,
        other => other.parse().ok()?,
    };
    if n < 0 {
        return None;
    }
    let unit = unit.trim_end_matches('.').trim_end_matches('s');
    let step = match unit {
        "second" | "sec" => 1_000,
        "minute" | "min" => MINUTE_MS,
        "hour" | "hr" => HOUR_MS,
        "day" => DAY_MS,
        _ => return None,
    };
    Some(n.saturating_mul(step).min(365 * DAY_MS))
}

fn parse_every_hours(words: &[String]) -> Option<u32> {
    if words.iter().any(|word| word == "hourly") {
        return Some(1);
    }
    let every = words
        .iter()
        .position(|word| word == "every" || word == "each")?;
    let next = words.get(every + 1)?.as_str();
    if matches!(next, "hour" | "hr") {
        return Some(1);
    }
    let unit = words.get(every + 2)?.as_str();
    if !matches!(unit, "hour" | "hours" | "hr" | "hrs") {
        return None;
    }
    number_word(next).or_else(|| next.parse().ok())
}

fn number_word(word: &str) -> Option<u32> {
    const WORDS: [&str; 12] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
        "twelve",
    ];
    WORDS
        .iter()
        .position(|candidate| *candidate == word)
        .and_then(|index| u32::try_from(index + 1).ok())
}

fn parse_weekday(words: &[String]) -> Option<Weekday> {
    words.iter().find_map(|word| weekday_name(word))
}

fn weekday_name(word: &str) -> Option<Weekday> {
    const NAMES: &[(&str, Weekday)] = &[
        ("mondays", Weekday::Monday),
        ("monday", Weekday::Monday),
        ("mon", Weekday::Monday),
        ("tuesdays", Weekday::Tuesday),
        ("tuesday", Weekday::Tuesday),
        ("tue", Weekday::Tuesday),
        ("wednesdays", Weekday::Wednesday),
        ("wednesday", Weekday::Wednesday),
        ("wed", Weekday::Wednesday),
        ("thursdays", Weekday::Thursday),
        ("thursday", Weekday::Thursday),
        ("thu", Weekday::Thursday),
        ("fridays", Weekday::Friday),
        ("friday", Weekday::Friday),
        ("fri", Weekday::Friday),
        ("saturdays", Weekday::Saturday),
        ("saturday", Weekday::Saturday),
        ("sat", Weekday::Saturday),
        ("sundays", Weekday::Sunday),
        ("sunday", Weekday::Sunday),
        ("sun", Weekday::Sunday),
    ];
    NAMES
        .iter()
        .find(|(name, _)| *name == word)
        .map(|(_, day)| *day)
}

/// The clock time in the words. A written number wins over a part of the day;
/// with "evening", "night" or "afternoon" a bare 1–11 is read as p.m., and
/// with "night" or "midnight" a bare 12 is midnight. A written am/pm is kept.
fn parse_clock(words: &[String]) -> Option<(u8, u8)> {
    let has = |wanted: &[&str]| words.iter().any(|word| wanted.contains(&word.as_str()));
    let night = &["night", "nights", "nightly", "tonight"];
    let later_in_day = has(&["afternoon", "evening", "evenings"]) || has(night);
    let twelve_is_midnight = has(night) || has(&["midnight"]);
    for word in words {
        if let Some((hour, minute)) = parse_hhmm(word) {
            let written_meridiem = word.ends_with("am") || word.ends_with("pm");
            if !written_meridiem && hour == 12 && twelve_is_midnight {
                return Some((0, minute));
            }
            if later_in_day && !written_meridiem && (1..12).contains(&hour) {
                return Some((hour + 12, minute));
            }
            return Some((hour, minute));
        }
    }
    if has(&["noon", "midday", "lunchtime"]) {
        return Some((12, 0));
    }
    if has(&["midnight"]) {
        return Some((0, 0));
    }
    if has(&["morning", "mornings"]) {
        return Some((9, 0));
    }
    if has(&["afternoon", "afternoons"]) {
        return Some((15, 0));
    }
    if has(&["evening", "evenings"]) {
        return Some((18, 0));
    }
    if has(&["night", "nights", "nightly", "tonight"]) {
        return Some((21, 0));
    }
    None
}

fn parse_hhmm(token: &str) -> Option<(u8, u8)> {
    let compact = token.replace('.', "");
    // Own the digits so a trailing am/pm can be stripped without a lifetime tie.
    let (digits, meridiem) = if let Some(rest) = compact.strip_suffix("pm") {
        (rest.to_owned(), Some(true))
    } else if let Some(rest) = compact.strip_suffix("am") {
        (rest.to_owned(), Some(false))
    } else {
        (compact, None)
    };
    // "615" and "0615" are how people write 6:15 when they skip the colon.
    let (hour_s, minute_s) = clock_parts(&digits)?;
    let hour: u8 = hour_s.parse().ok()?;
    let minute: u8 = minute_s.parse().ok()?;
    if minute > 59 {
        return None;
    }
    let hour = match meridiem {
        Some(true) if hour < 12 => hour + 12,
        Some(false) if hour == 12 => 0,
        _ => hour,
    };
    if hour > 23 {
        return None;
    }
    Some((hour, minute))
}

/// `H`, `HH`, `HMM`, `HHMM`, or `H:MM` / `HH:MM`. Anything else is not a clock.
fn clock_parts(digits: &str) -> Option<(&str, &str)> {
    if let Some(split) = digits.split_once(':') {
        return Some(split);
    }
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    match digits.len() {
        1 | 2 => Some((digits, "0")),
        3 => Some((&digits[..1], &digits[1..])),
        4 => Some((&digits[..2], &digits[2..])),
        _ => None,
    }
}

/// "5 Jan" for a day count since 1970-01-01 (proleptic Gregorian).
fn civil_date(days: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (_, month, day) = civil_from_days(days);
    let name = usize::try_from(month - 1)
        .ok()
        .and_then(|index| MONTHS.get(index))
        .copied()
        .unwrap_or("Jan");
    format!("{day} {name}")
}

/// The first time on the clock at `hour:minute` strictly after `after`, on
/// the given weekday, or on a Monday to Friday when asked.
fn next_local(
    after: LocalTime,
    hour: u8,
    minute: u8,
    weekday: Option<Weekday>,
    weekdays_only: bool,
) -> LocalTime {
    for add in 0..8 {
        let candidate = LocalTime::new(after.days + add, hour, minute);
        if candidate <= after {
            continue;
        }
        let day = Weekday::from_unix_days(candidate.days);
        if weekdays_only && matches!(day, Weekday::Saturday | Weekday::Sunday) {
            continue;
        }
        if weekday.is_some_and(|wanted| wanted != day) {
            continue;
        }
        return candidate;
    }
    LocalTime::new(after.days + 1, hour, minute)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NINE: i64 = 9 * HOUR_MS;

    fn utc() -> LocalZone {
        LocalZone::utc()
    }

    fn fixed(minutes: i32) -> LocalZone {
        LocalZone::fixed_offset(minutes)
    }

    /// A zone with real daylight-saving rules, from a POSIX TZ string, so the
    /// tests never depend on this computer's zone database.
    fn rules(posix: &str) -> LocalZone {
        LocalZone::new(jiff::tz::TimeZone::posix(posix).expect("valid zone rules"))
    }

    fn from_civil(days: i64, hour: u8, minute: u8, zone: &LocalZone) -> Timestamp {
        zone.instant(LocalTime::new(days, hour, minute))
    }

    fn civil_clock(at: Timestamp, zone: &LocalZone) -> LocalTime {
        zone.local(at)
    }

    /// The instant of a UTC date and time, written the way people read it.
    fn utc_at(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> Timestamp {
        Timestamp(days_from_civil(year, month, day) * DAY_MS + hour * HOUR_MS + minute * MINUTE_MS)
    }

    fn date(year: i64, month: i64, day: i64) -> i64 {
        days_from_civil(year, month, day)
    }

    /// Wording whose meaning does not depend on today's date.
    fn parse(words: &str) -> ScheduleCadence {
        parse_cadence(words, Timestamp(0), &utc()).expect("understood cadence")
    }

    fn book_with(item: ScheduleItem) -> ScheduleBook {
        ScheduleBook {
            next_seq: 1,
            schedules: vec![item],
            runs: Vec::new(),
        }
    }

    #[test]
    fn a_new_workspace_has_no_schedules() {
        assert_eq!(default_schedules(), Vec::<ScheduleItem>::new());
        let stats = compute_stats(&ScheduleBook::default(), Timestamp(0), &utc());
        assert_eq!(stats.total_schedules, 0);
        assert_eq!(stats.active_schedules, 0);
        assert_eq!(stats.runs_today, 0);
        assert_eq!(stats.success_rate_pct, 0);
    }

    #[test]
    fn parses_plain_words_cadence() {
        assert_eq!(parse(""), ScheduleCadence::Daily { hour: 9, minute: 0 });
        assert_eq!(
            parse("daily"),
            ScheduleCadence::Daily { hour: 9, minute: 0 }
        );
        assert_eq!(
            parse("every morning"),
            ScheduleCadence::Daily { hour: 9, minute: 0 }
        );
        assert_eq!(
            parse("every morning at 7:30"),
            ScheduleCadence::Daily {
                hour: 7,
                minute: 30
            }
        );
        assert_eq!(
            parse("weekdays at 9"),
            ScheduleCadence::Weekdays { hour: 9, minute: 0 }
        );
        assert_eq!(
            parse("every 4 hours"),
            ScheduleCadence::EveryHours { hours: 4 }
        );
        assert_eq!(
            parse("every hour"),
            ScheduleCadence::EveryHours { hours: 1 }
        );
        assert_eq!(
            parse("fridays at 16:00"),
            ScheduleCadence::Weekly {
                weekday: Weekday::Friday,
                hour: 16,
                minute: 0
            }
        );
        assert_eq!(
            parse("fridays at 4pm"),
            ScheduleCadence::Weekly {
                weekday: Weekday::Friday,
                hour: 16,
                minute: 0
            }
        );
        assert_eq!(
            parse("every day at 12:00"),
            ScheduleCadence::Daily {
                hour: 12,
                minute: 0
            }
        );
        assert_eq!(
            parse("every day at 9pm"),
            ScheduleCadence::Daily {
                hour: 21,
                minute: 0
            }
        );
        assert_eq!(
            parse("mondays at 8"),
            ScheduleCadence::Weekly {
                weekday: Weekday::Monday,
                hour: 8,
                minute: 0
            }
        );
        assert_eq!(
            parse("Daily · 09:00 GST"),
            ScheduleCadence::Daily { hour: 9, minute: 0 }
        );
        assert_eq!(
            parse("every morning at 6:15 am"),
            ScheduleCadence::Daily {
                hour: 6,
                minute: 15
            }
        );
        assert_eq!(
            parse("every morning at 615 am"),
            ScheduleCadence::Daily {
                hour: 6,
                minute: 15
            }
        );
        assert_eq!(
            parse("in 1 minute"),
            ScheduleCadence::Once {
                delay_ms: MINUTE_MS
            }
        );
        assert_eq!(
            parse("in a minute"),
            ScheduleCadence::Once {
                delay_ms: MINUTE_MS
            }
        );
        assert_eq!(parse("just once"), ScheduleCadence::Once { delay_ms: 0 });
        assert_eq!(
            parse("3:53"),
            ScheduleCadence::Daily {
                hour: 3,
                minute: 53
            }
        );
    }

    #[test]
    fn delay_and_once_phrases_are_one_shot_not_daily() {
        let now = Timestamp(1_000_000);
        for phrase in ["in 1 minute", "in a minute"] {
            let cadence = parse(phrase);
            assert!(
                matches!(
                    cadence,
                    ScheduleCadence::Once {
                        delay_ms: MINUTE_MS
                    }
                ),
                "{phrase} became {cadence:?}"
            );
            assert_eq!(
                next_run_after(cadence, &utc(), now),
                Timestamp(now.0 + MINUTE_MS)
            );
            let label = cadence.label();
            assert!(!label.contains("Every day"), "{phrase} labeled {label}");
            assert_eq!(label, "Once, in 1 minute");
        }
        let once = parse("just once");
        assert_eq!(once, ScheduleCadence::Once { delay_ms: 0 });
        let once_next = next_run_after(once, &utc(), now);
        assert_eq!(once_next, now);
        assert!(once_next.0 - now.0 < MINUTE_MS);
        assert_eq!(once.label(), "Once, soon");
        assert!(!once.label().contains("Every day"));
    }

    fn one_off_send(book: &mut ScheduleBook, cadence: &str, now: Timestamp) -> ScheduleItem {
        let send = ScheduledSend {
            channel: ChannelKind::WhatsApp,
            recipient: "+44 7000 000000".into(),
            text: "on my way".into(),
        };
        create_in_book(
            book,
            "Text Mum",
            cadence,
            "Text Mum",
            Some(send),
            now,
            &utc(),
        )
        .expect("create")
    }

    /// Regression: trying a one-off message in chat paused it, so it was
    /// never sent at its time.
    #[test]
    fn trying_a_one_off_message_in_chat_does_not_cancel_it() {
        let mut book = ScheduleBook::default();
        let item = one_off_send(&mut book, "in 2 hours", Timestamp(0));
        let fire = run_now_in_book(&mut book, &item.id, Some("chat-1".into()), Timestamp(5))
            .expect("run now");
        assert_eq!(fire, None, "the chat already asked");
        assert_eq!(book.schedules[0].status, ScheduleStatus::Active);
        assert_eq!(book.schedules[0].next_run_at, item.next_run_at);
        assert!(book.is_running(&item.id));
        assert!(complete_run(&mut book, "chat-1", true, None, Timestamp(9)));
        let due = tick(&mut book, item.next_run_at, &utc());
        assert_eq!(due.fire.len(), 1, "the message still goes out at its time");

        // A one-off question tried in chat has been answered: it is done.
        let mut book = ScheduleBook::default();
        let asked = create_in_book(
            &mut book,
            "Brief",
            "in 2 hours",
            "Give me a briefing",
            None,
            Timestamp(0),
            &utc(),
        )
        .expect("create");
        run_now_in_book(&mut book, &asked.id, Some("chat-2".into()), Timestamp(5))
            .expect("run now");
        assert_eq!(book.schedules[0].status, ScheduleStatus::Paused);
        // A run still going is not started a second time.
        assert_eq!(
            run_now_in_book(&mut book, &asked.id, None, Timestamp(6)).expect("busy"),
            None
        );
        assert_eq!(book.runs.len(), 1);
    }

    /// Regression: switching a paused one-off back on counted its delay again
    /// from now, and a one-off that had already sent could be sent again.
    #[test]
    fn switching_a_one_off_back_on_keeps_its_time_and_never_sends_twice() {
        let mut book = ScheduleBook::default();
        let item = one_off_send(&mut book, "in 15 hours", Timestamp(0));
        let due = item.next_run_at;
        pause_in_book(&mut book, &item.id).expect("pause");
        resume_in_book(&mut book, &item.id, Timestamp(14 * HOUR_MS), &utc()).expect("resume");
        assert_eq!(book.schedules[0].status, ScheduleStatus::Active);
        assert_eq!(book.schedules[0].next_run_at, due);

        let fired = tick(&mut book, due, &utc());
        let session = fired.fire[0].session_id.clone();
        assert_eq!(book.schedules[0].status, ScheduleStatus::Paused);
        // Still sending: not armed again.
        assert!(resume_in_book(&mut book, &item.id, Timestamp(due.0 + 1), &utc()).is_err());
        assert!(complete_run(&mut book, &session, true, None, due));
        let refused = resume_in_book(&mut book, &item.id, Timestamp(due.0 + 5), &utc())
            .expect_err("it already sent");
        assert!(refused.0.contains("already run"), "{refused}");
        assert_eq!(book.schedules[0].status, ScheduleStatus::Paused);
        assert_eq!(
            tick(&mut book, Timestamp(due.0 + DAY_MS), &utc()).fire,
            vec![]
        );

        // A send that failed can be switched on to try again.
        let mut book = ScheduleBook::default();
        let item = one_off_send(&mut book, "in 1 minute", Timestamp(0));
        let fired = tick(&mut book, item.next_run_at, &utc());
        assert!(complete_run(
            &mut book,
            &fired.fire[0].session_id,
            false,
            Some("No connection".into()),
            item.next_run_at
        ));
        resume_in_book(&mut book, &item.id, Timestamp(5 * MINUTE_MS), &utc()).expect("retry");
        assert_eq!(book.schedules[0].status, ScheduleStatus::Active);
    }

    /// Regression: each run was counted from the tick that noticed it, so
    /// "every hour" slid up to a minute later with every run.
    #[test]
    fn every_hour_stays_on_its_hour_when_ticks_arrive_late() {
        let mut book = ScheduleBook::default();
        let item = create_in_book(
            &mut book,
            "Check",
            "every hour",
            "Check the inbox",
            None,
            Timestamp(0),
            &utc(),
        )
        .expect("create");
        assert_eq!(item.next_run_at, Timestamp(HOUR_MS));
        for run in 1..=24 {
            let late = Timestamp(run * HOUR_MS + 50_000);
            let effect = tick(&mut book, late, &utc());
            assert_eq!(effect.fire.len(), 1, "run {run}");
            assert!(complete_run(
                &mut book,
                &effect.fire[0].session_id,
                true,
                None,
                late
            ));
            assert_eq!(
                book.schedules[0].next_run_at,
                Timestamp((run + 1) * HOUR_MS)
            );
        }
        // Closed for a while: the missed hours are skipped, not run in a row.
        let back = Timestamp(30 * HOUR_MS + 10 * MINUTE_MS);
        assert_eq!(tick(&mut book, back, &utc()).fire.len(), 1);
        assert_eq!(book.schedules[0].next_run_at, Timestamp(31 * HOUR_MS));
    }

    /// Regression: a full history pushed out a run that was still going, so
    /// its task could fire again beside it.
    #[test]
    fn a_run_still_going_is_never_pushed_out_of_a_full_history() {
        let mut book = ScheduleBook::default();
        let run = |id: usize, open: bool| ScheduleRun {
            id: format!("sched-run-{id}"),
            schedule_id: if open { "sched-1" } else { "sched-2" }.into(),
            session_id: format!("session-{id}"),
            started_at: Timestamp(0),
            finished_at: (!open).then_some(Timestamp(1)),
            outcome: (!open).then_some(RunOutcome::Succeeded),
            error: None,
            planned_at: None,
        };
        book.push_run(run(0, true));
        for id in 1..=MAX_RUNS + 20 {
            book.push_run(run(id, false));
        }
        assert_eq!(book.runs.len(), MAX_RUNS);
        assert_eq!(book.runs[0].id, "sched-run-0");
        assert!(book.is_running("sched-1"));
        assert_eq!(
            book.runs[1].id, "sched-run-22",
            "the oldest finished go first"
        );
        assert!(complete_run(
            &mut book,
            "session-0",
            true,
            None,
            Timestamp(2)
        ));
    }

    #[test]
    fn one_shot_fires_once_then_a_later_tick_does_not() {
        let mut book = ScheduleBook::default();
        let now = Timestamp(0);
        let item = create_in_book(
            &mut book,
            "Wake Ryan",
            "in 1 minute",
            "text Ryan: wake up from sovra",
            None,
            now,
            &utc(),
        )
        .expect("create");
        assert_eq!(
            item.cadence,
            ScheduleCadence::Once {
                delay_ms: MINUTE_MS
            }
        );
        assert_eq!(item.cadence_label(), "Once, in 1 minute");
        assert!(!item.cadence_label().contains("Every day"));
        assert_eq!(item.next_run_at, Timestamp(MINUTE_MS));

        let too_soon = tick(&mut book, Timestamp(MINUTE_MS - 1), &utc());
        assert_eq!(too_soon.fire, Vec::new());

        let due = tick(&mut book, Timestamp(MINUTE_MS), &utc());
        assert_eq!(due.fire.len(), 1);
        assert!(due.fire[0].prompt.contains("wake up from sovra"));
        let session = due.fire[0].session_id.clone();
        assert_eq!(book.schedules[0].status, ScheduleStatus::Paused);
        assert!(complete_run(
            &mut book,
            &session,
            true,
            None,
            Timestamp(MINUTE_MS + 1)
        ));

        let later = tick(&mut book, Timestamp(MINUTE_MS * 10), &utc());
        assert_eq!(later.fire, Vec::new(), "one-shot must not fire again");
        assert_eq!(later.skipped, Vec::<String>::new());
        assert_eq!(book.schedules[0].status, ScheduleStatus::Paused);
    }

    #[test]
    fn create_persists_a_timed_send_and_tick_carries_it() {
        let mut book = ScheduleBook::default();
        let send = ScheduledSend {
            channel: ChannelKind::WhatsApp,
            recipient: "+44 7347 529758".into(),
            text: "wake up from sovra".into(),
        };
        let item = create_in_book(
            &mut book,
            "Wake Ryan",
            "in 1 minute",
            "Send Ryan a WhatsApp: wake up from sovra",
            Some(send.clone()),
            Timestamp(0),
            &utc(),
        )
        .expect("create");
        assert_eq!(item.send.as_ref(), Some(&send));
        let json = serde_json::to_string(&item).expect("json");
        let loaded: ScheduleItem = serde_json::from_str(&json).expect("reload");
        assert_eq!(loaded.send, Some(send.clone()));
        let missing: ScheduleItem = serde_json::from_str(
            r#"{"id":"sched-1","name":"Brief","cadence":{"daily":{"hour":9,"minute":0}},"prompt":"Say hello","status":"active","created_at":0,"next_run_at":0,"tz_offset_minutes":0}"#,
        )
        .expect("old json");
        assert_eq!(missing.send, None);
        assert_eq!(missing.research, None);

        let due = tick(&mut book, Timestamp(MINUTE_MS), &utc());
        assert_eq!(due.fire.len(), 1);
        assert_eq!(due.fire[0].send.as_ref(), Some(&send));
        assert_eq!(
            due.fire[0].send.as_ref().expect("send").text,
            "wake up from sovra"
        );
        assert!(
            create_in_book(
                &mut ScheduleBook::default(),
                "Empty send",
                "in 1 minute",
                "do it",
                Some(ScheduledSend {
                    channel: ChannelKind::WhatsApp,
                    recipient: String::new(),
                    text: "hi".into(),
                }),
                Timestamp(0),
                &utc(),
            )
            .is_err()
        );
        let name_only = create_in_book(
            &mut ScheduleBook::default(),
            "Wake Ryan",
            "in 1 minute",
            "Send Ryan a WhatsApp: wake up from sovra",
            Some(ScheduledSend {
                channel: ChannelKind::WhatsApp,
                recipient: "Ryan".into(),
                text: "wake up from sovra".into(),
            }),
            Timestamp(0),
            &utc(),
        );
        let err = name_only.expect_err("first name is not a timed-send recipient");
        assert!(err.to_string().contains("first name"), "{err}");

        let mut failed_book = ScheduleBook::default();
        let failed = create_in_book(
            &mut failed_book,
            "Wake Ryan",
            "in 1 minute",
            "Send the text",
            Some(ScheduledSend {
                channel: ChannelKind::WhatsApp,
                recipient: "+44 7347 529758".into(),
                text: "wake up from sovra".into(),
            }),
            Timestamp(0),
            &utc(),
        )
        .expect("phone is concrete");
        let due_failed = tick(&mut failed_book, Timestamp(MINUTE_MS), &utc());
        assert_eq!(due_failed.fire.len(), 1);
        assert!(complete_run(
            &mut failed_book,
            &due_failed.fire[0].session_id,
            false,
            Some(
                "For a timed WhatsApp, use the international phone number starting with +.".into()
            ),
            Timestamp(MINUTE_MS + 1),
        ));
        let label = failed.last_result_label(&failed_book.runs, Timestamp(MINUTE_MS + 1));
        assert!(label.contains("Didn't finish"), "{label}");
        assert!(label.contains("international phone number"), "{label}");

        let mut soon_book = ScheduleBook::default();
        let soon = create_in_book(
            &mut soon_book,
            "Soon ping",
            "just once",
            "Say hello",
            None,
            Timestamp(5_000),
            &utc(),
        )
        .expect("create soon");
        assert_eq!(soon.cadence_label(), "Once, soon");
        let first = tick(&mut soon_book, Timestamp(5_000), &utc());
        assert_eq!(first.fire.len(), 1);
        assert!(complete_run(
            &mut soon_book,
            &first.fire[0].session_id,
            true,
            None,
            Timestamp(5_001)
        ));
        let again = tick(&mut soon_book, Timestamp(5_000 + DAY_MS), &utc());
        assert_eq!(again.fire, Vec::new());
    }

    #[test]
    fn morning_615_is_0615_in_dubai_not_nine_or_utc() {
        const DUBAI: i32 = 240;
        for phrase in ["every morning at 6:15 am", "every morning at 615 am"] {
            let cadence = parse(phrase);
            assert_eq!(
                cadence,
                ScheduleCadence::Daily {
                    hour: 6,
                    minute: 15
                },
                "{phrase}"
            );
            let midnight = from_civil(20_000, 0, 0, &fixed(DUBAI));
            let next = next_run_after(cadence, &fixed(DUBAI), midnight);
            assert_eq!(next, from_civil(20_000, 6, 15, &fixed(DUBAI)), "{phrase}");
            let utc = civil_clock(next, &utc());
            assert_eq!((utc.hour, utc.minute), (2, 15), "{phrase}");
            let dubai = civil_clock(next, &fixed(DUBAI));
            assert_eq!((dubai.hour, dubai.minute), (6, 15), "{phrase}");
        }
    }

    #[test]
    fn next_run_advances_from_the_supplied_timestamp() {
        let daily = ScheduleCadence::Daily { hour: 9, minute: 0 };
        assert_eq!(next_run_after(daily, &utc(), Timestamp(0)), Timestamp(NINE));
        assert_eq!(
            next_run_after(daily, &utc(), Timestamp(NINE)),
            Timestamp(NINE + DAY_MS)
        );
        let weekdays = ScheduleCadence::Weekdays { hour: 9, minute: 0 };
        // Friday 15:00 UTC 1970-01-02 → Monday 09:00.
        let friday_afternoon = Timestamp(DAY_MS + 15 * HOUR_MS);
        assert_eq!(
            next_run_after(weekdays, &utc(), friday_afternoon),
            Timestamp(4 * DAY_MS + NINE)
        );
        let fridays = ScheduleCadence::Weekly {
            weekday: Weekday::Friday,
            hour: 16,
            minute: 0,
        };
        assert_eq!(
            next_run_after(fridays, &utc(), Timestamp(0)),
            Timestamp(DAY_MS + 16 * HOUR_MS)
        );
        assert_eq!(
            next_run_after(
                ScheduleCadence::EveryHours { hours: 4 },
                &utc(),
                Timestamp(0)
            ),
            Timestamp(4 * HOUR_MS)
        );
    }

    #[test]
    fn pause_prevents_a_due_tick_from_firing() {
        let mut book = book_with(ScheduleItem {
            id: "sched-1".into(),
            name: "Brief".into(),
            cadence: ScheduleCadence::Daily { hour: 9, minute: 0 },
            prompt: "Say hello".into(),
            send: None,
            research: None,
            status: ScheduleStatus::Paused,
            created_at: Timestamp(0),
            next_run_at: Timestamp(NINE),
            tz_offset_minutes: 0,
            due_local: None,
        });
        let effect = tick(&mut book, Timestamp(NINE), &utc());
        assert_eq!(effect.fire, Vec::new());
        assert_eq!(effect.skipped, Vec::<String>::new());
    }

    #[test]
    fn due_active_fires_and_overlap_skips() {
        let mut book = book_with(ScheduleItem {
            id: "sched-1".into(),
            name: "Brief".into(),
            cadence: ScheduleCadence::Daily { hour: 9, minute: 0 },
            prompt: "Say hello".into(),
            send: None,
            research: None,
            status: ScheduleStatus::Active,
            created_at: Timestamp(0),
            next_run_at: Timestamp(NINE),
            tz_offset_minutes: 0,
            due_local: None,
        });
        let first = tick(&mut book, Timestamp(NINE), &utc());
        assert_eq!(first.fire.len(), 1);
        assert_eq!(first.fire[0].prompt, "[Schedule: Brief] Say hello");
        assert!(book.in_flight("sched-1"));
        book.schedules[0].next_run_at = Timestamp(NINE);
        let second = tick(&mut book, Timestamp(NINE), &utc());
        assert_eq!(second.fire, Vec::new());
        assert_eq!(second.skipped, ["sched-1"]);
        let now = Timestamp(NINE + DAY_MS);
        assert!(fail_stale_runs(&mut book, now));
        assert!(!book.in_flight("sched-1"));
        let next = book.schedules[0].next_run_at;
        let third = tick(&mut book, next, &utc());
        assert_eq!(third.fire.len(), 1);
        assert_eq!(third.skipped, Vec::<String>::new());
    }

    #[test]
    fn stats_and_success_rate_come_from_recorded_runs() {
        let mut book = book_with(ScheduleItem {
            id: "sched-1".into(),
            name: "Brief".into(),
            cadence: ScheduleCadence::Daily { hour: 9, minute: 0 },
            prompt: "Say hello".into(),
            send: None,
            research: None,
            status: ScheduleStatus::Active,
            created_at: Timestamp(0),
            next_run_at: Timestamp(NINE + DAY_MS),
            tz_offset_minutes: 0,
            due_local: None,
        });
        book.runs = vec![
            ScheduleRun {
                id: "r1".into(),
                schedule_id: "sched-1".into(),
                session_id: "s1".into(),
                started_at: Timestamp(NINE),
                finished_at: Some(Timestamp(NINE + 1)),
                outcome: Some(RunOutcome::Succeeded),
                error: None,
                planned_at: None,
            },
            ScheduleRun {
                id: "r2".into(),
                schedule_id: "sched-1".into(),
                session_id: "s2".into(),
                started_at: Timestamp(NINE + HOUR_MS),
                finished_at: Some(Timestamp(NINE + HOUR_MS + 1)),
                outcome: Some(RunOutcome::Succeeded),
                error: None,
                planned_at: None,
            },
            ScheduleRun {
                id: "r3".into(),
                schedule_id: "sched-1".into(),
                session_id: "s3".into(),
                started_at: Timestamp(NINE + 2 * HOUR_MS),
                finished_at: Some(Timestamp(NINE + 2 * HOUR_MS + 1)),
                outcome: Some(RunOutcome::Failed),
                error: None,
                planned_at: None,
            },
        ];
        let stats = compute_stats(&book, Timestamp(NINE + 3 * HOUR_MS), &utc());
        assert_eq!(stats.total_schedules, 1);
        assert_eq!(stats.active_schedules, 1);
        assert_eq!(stats.runs_today, 3);
        assert_eq!(stats.success_rate_pct, 66);
        assert_eq!(stats.success_rate(), Some(66));
        // No finished run yet is "no rate", not 0%.
        let mut unfinished = book.clone();
        for run in &mut unfinished.runs {
            run.outcome = None;
            run.finished_at = None;
        }
        let none = compute_stats(&unfinished, Timestamp(NINE + 3 * HOUR_MS), &utc());
        assert_eq!(none.success_rate(), None);
        assert_eq!(
            compute_stats(&ScheduleBook::default(), Timestamp(0), &utc()).success_rate(),
            None
        );
        // The row-placed marks agree with the named ones, and the newest run
        // per task is found in one pass.
        let lanes = lane_marks(
            &book.schedules,
            &book.runs,
            Timestamp(NINE + 3 * HOUR_MS),
            TimelineRange::Hours24,
        );
        let named = timeline_marks(&book, Timestamp(NINE + 3 * HOUR_MS), TimelineRange::Hours24);
        assert_eq!(lanes.len(), named.len());
        assert!(lanes.iter().zip(&named).all(|(lane, mark)| lane.lane == 0
            && lane.at == mark.at
            && lane.kind == mark.kind
            && mark.schedule_name == "Brief"));
        assert_eq!(
            latest_runs(&book.runs)
                .get("sched-1")
                .map(|run| run.id.as_str()),
            Some("r3")
        );
        assert_eq!(
            ScheduleItem::result_label(
                latest_runs(&book.runs).get("sched-1").copied(),
                Timestamp(NINE + 3 * HOUR_MS)
            ),
            book.schedules[0].last_result_label(&book.runs, Timestamp(NINE + 3 * HOUR_MS))
        );
        let marks = timeline_marks(&book, Timestamp(NINE + 3 * HOUR_MS), TimelineRange::Hours24);
        assert!(
            marks
                .iter()
                .any(|mark| mark.kind == TimelineMarkKind::Succeeded)
        );
        assert!(marks.iter().any(|mark| mark.kind == TimelineMarkKind::Next));
    }

    #[test]
    fn research_job_binds_one_group_and_refuses_a_guess() {
        let group = SyncedGroup {
            id: "120363419000000001@g.us".into(),
            subject: "The Gentlemen".into(),
        };
        let request = ResearchRequest {
            channel: ChannelKind::WhatsApp,
            recipient: "The Gentlemen".into(),
            query: "investments in AI in the UAE".into(),
        };
        let mut book = ScheduleBook::default();
        let item = create_research_in_book(
            &mut book,
            "UAE AI",
            "every morning at 615 am",
            "Search and send a short note",
            request,
            std::slice::from_ref(&group),
            Timestamp(0),
            &fixed(240),
        )
        .expect("unique group");
        assert!(item.send.is_none());
        let saved = item.research.expect("research job");
        assert_eq!(saved.recipient, group.id);
        assert_eq!(saved.query, "investments in AI in the UAE");
        assert_eq!(
            item.cadence,
            ScheduleCadence::Daily {
                hour: 6,
                minute: 15
            }
        );
        assert_eq!(book.schedules.len(), 1);

        let by_id = create_research_in_book(
            &mut ScheduleBook::default(),
            "UAE AI",
            "every morning at 6:15 am",
            "Search and send a short note",
            ResearchRequest {
                channel: ChannelKind::WhatsApp,
                recipient: group.id.clone(),
                query: "investments in AI in the UAE".into(),
            },
            std::slice::from_ref(&group),
            Timestamp(0),
            &fixed(240),
        )
        .expect("exact id");
        assert_eq!(by_id.research.expect("bound").recipient, group.id);

        let twin = SyncedGroup {
            id: "120363419000000002@g.us".into(),
            subject: "The Gentlemen".into(),
        };
        let mut ambiguous = ScheduleBook::default();
        let err = create_research_in_book(
            &mut ambiguous,
            "UAE AI",
            "every morning at 6:15 am",
            "Search and send a short note",
            ResearchRequest {
                channel: ChannelKind::WhatsApp,
                recipient: "The Gentlemen".into(),
                query: "investments in AI in the UAE".into(),
            },
            &[group.clone(), twin],
            Timestamp(0),
            &fixed(240),
        )
        .expect_err("ambiguous name");
        assert!(err.0.contains("More than one"), "{err}");
        assert_eq!(ambiguous.schedules, Vec::new());

        let mut unknown = ScheduleBook::default();
        let err = create_research_in_book(
            &mut unknown,
            "UAE AI",
            "every morning",
            "Search and send a short note",
            ResearchRequest {
                channel: ChannelKind::WhatsApp,
                recipient: "Missing".into(),
                query: "investments in AI in the UAE".into(),
            },
            std::slice::from_ref(&group),
            Timestamp(0),
            &fixed(240),
        )
        .expect_err("unknown group");
        assert!(err.0.contains("can't find"), "{err}");
        assert_eq!(unknown.schedules, Vec::new());

        let err = create_research_in_book(
            &mut ScheduleBook::default(),
            "UAE AI",
            "every morning",
            "Search and send a short note",
            ResearchRequest {
                channel: ChannelKind::Telegram,
                recipient: "The Gentlemen".into(),
                query: "investments in AI in the UAE".into(),
            },
            std::slice::from_ref(&group),
            Timestamp(0),
            &fixed(240),
        )
        .expect_err("telegram");
        assert!(err.0.contains("WhatsApp"), "{err}");

        let err = create_research_in_book(
            &mut ScheduleBook::default(),
            "UAE AI",
            "every morning",
            "Search and send a short note",
            ResearchRequest {
                channel: ChannelKind::WhatsApp,
                recipient: "The Gentlemen".into(),
                query: "  ".into(),
            },
            std::slice::from_ref(&group),
            Timestamp(0),
            &fixed(240),
        )
        .expect_err("empty query");
        assert!(err.0.contains("Say what to search for"), "{err}");

        let ranked = RankedSearch {
            hits: vec![crate::SearchHit {
                title: "UAE AI fund".into(),
                url: "https://example.com/uae-ai".into(),
                snippet: "STUB-FINDING-UAE-AI-FUND".into(),
                sources: Vec::new(),
            }],
            errors: Vec::new(),
            pages: Vec::new(),
        };
        let note = research_digest("investments in AI in the UAE", &ranked).expect("digest");
        assert!(note.contains("STUB-FINDING-UAE-AI-FUND"), "{note}");
        assert!(validate_message(&note).is_ok(), "{note}");
        let empty = research_digest(
            "investments in AI in the UAE",
            &RankedSearch {
                hits: Vec::new(),
                errors: vec!["offline".into()],
                pages: Vec::new(),
            },
        );
        assert!(empty.expect_err("no hits").contains("didn't find"));
    }

    #[test]
    fn labels_stay_in_plain_words() {
        let item = ScheduleItem {
            id: "sched-1".into(),
            name: "Brief".into(),
            cadence: parse("every morning at 7:30"),
            prompt: "Say hello".into(),
            send: None,
            research: None,
            status: ScheduleStatus::Active,
            created_at: Timestamp(0),
            next_run_at: Timestamp(7 * HOUR_MS + 30 * MINUTE_MS + DAY_MS),
            tz_offset_minutes: 0,
            due_local: None,
        };
        assert_eq!(item.cadence_label(), "Every day at 7:30");
        assert_eq!(
            item.next_run_label(Timestamp(0), &utc()),
            "Tomorrow at 7:30"
        );
        assert_eq!(item.last_result_label(&[], Timestamp(0)), "Never run");
        assert!(!item.cadence_label().contains("GST"));
    }

    #[test]
    fn a_detached_pm_and_parts_of_the_day_set_the_right_hour() {
        let daily = |hour, minute| ScheduleCadence::Daily { hour, minute };
        assert_eq!(parse("every day at 9 pm"), daily(21, 0));
        assert_eq!(parse("every day at 9:30 p.m."), daily(21, 30));
        assert_eq!(parse("every day at 7 AM"), daily(7, 0));
        assert_eq!(parse("every evening at 7"), daily(19, 0));
        assert_eq!(parse("every night at 10"), daily(22, 0));
        assert_eq!(parse("every evening at 7am"), daily(7, 0));
        assert_eq!(parse("every day at noon"), daily(12, 0));
        assert_eq!(parse("every afternoon"), daily(15, 0));
        assert_eq!(parse("daily at midnight"), daily(0, 0));
        assert_eq!(parse("every day at 8 o'clock"), daily(8, 0));
        assert_eq!(parse("hourly"), ScheduleCadence::EveryHours { hours: 1 });
        assert_eq!(
            parse("every two hours"),
            ScheduleCadence::EveryHours { hours: 2 }
        );
        assert_eq!(
            parse("every 3 hrs"),
            ScheduleCadence::EveryHours { hours: 3 }
        );
        assert_eq!(
            parse("Weekdays at 8:30 UTC"),
            ScheduleCadence::Weekdays {
                hour: 8,
                minute: 30
            }
        );
    }

    #[test]
    fn wording_sovra_cannot_honour_is_refused_not_run_daily_at_nine() {
        for phrase in [
            "every 30 minutes",
            "every half hour",
            "every 2 days",
            "every other day",
            "monthly",
            "every month on the 1st",
            "every 2 weeks on monday",
            "weekly",
            "every week",
            "weekends at 10",
            "whenever you like",
            "soonish",
        ] {
            let refused = parse_cadence(phrase, Timestamp(0), &utc());
            assert!(refused.is_err(), "{phrase} became {refused:?}");
        }
        let mut book = ScheduleBook::default();
        let error = create_in_book(
            &mut book,
            "Stretch",
            "every 30 minutes",
            "Remind me to stretch",
            None,
            Timestamp(0),
            &utc(),
        )
        .expect_err("a refused cadence saves nothing");
        assert!(error.0.contains("every hour"), "{error}");
        assert_eq!(book.schedules, Vec::new());
    }

    #[test]
    fn dated_phrases_fire_once_at_that_clock_time() {
        // A Friday, 10:00 in Dubai.
        let friday = 20_000;
        assert_eq!(Weekday::from_unix_days(friday), Weekday::Friday);
        let tz = fixed(240);
        let now = from_civil(friday, 10, 0, &tz);
        let once_at = |phrase: &str| match parse_cadence(phrase, now, &tz) {
            Ok(ScheduleCadence::OnceAt { at }) => tz.instant(at),
            other => panic!("{phrase} became {other:?}"),
        };
        assert_eq!(once_at("tomorrow at 9"), from_civil(friday + 1, 9, 0, &tz));
        assert_eq!(once_at("tomorrow"), from_civil(friday + 1, 9, 0, &tz));
        assert_eq!(
            once_at("tomorrow evening at 7"),
            from_civil(friday + 1, 19, 0, &tz)
        );
        assert_eq!(once_at("today at 5 pm"), from_civil(friday, 17, 0, &tz));
        assert_eq!(once_at("tonight"), from_civil(friday, 21, 0, &tz));
        assert_eq!(once_at("this evening at 7"), from_civil(friday, 19, 0, &tz));
        assert_eq!(once_at("this afternoon"), from_civil(friday, 15, 0, &tz));
        assert_eq!(
            once_at("next Monday at 8"),
            from_civil(friday + 3, 8, 0, &tz)
        );
        assert_eq!(
            once_at("this friday at 4pm"),
            from_civil(friday, 16, 0, &tz)
        );
        assert!(
            parse_cadence("today at 9", now, &tz).is_err(),
            "already passed"
        );
        assert!(parse_cadence("today", now, &tz).is_err(), "needs a time");
        assert_eq!(
            parse_cadence("every friday at 4pm", now, &tz),
            Ok(ScheduleCadence::Weekly {
                weekday: Weekday::Friday,
                hour: 16,
                minute: 0
            }),
            "\"every\" still repeats"
        );

        let mut book = ScheduleBook::default();
        let item = create_in_book(
            &mut book,
            "Call",
            "tomorrow at 9",
            "Call mum",
            None,
            now,
            &tz,
        )
        .expect("create");
        assert_eq!(item.next_run_at, from_civil(friday + 1, 9, 0, &tz));
        assert_eq!(item.cadence_label(), "Once, on 5 Oct at 9:00");
        assert_eq!(item.next_run_label(now, &tz), "Tomorrow at 9:00");
        let uneven = create_in_book(
            &mut book,
            "Lunch",
            "tomorrow at 12:15",
            "Lunch",
            None,
            now,
            &tz,
        )
        .expect("create");
        assert_eq!(uneven.cadence_label(), "Once, on 5 Oct at 12:15");
        let fired = tick(&mut book, item.next_run_at, &tz);
        assert_eq!(fired.fire.len(), 1);
        assert_eq!(book.schedules[0].status, ScheduleStatus::Paused);
        assert_eq!(book.schedules[1].status, ScheduleStatus::Active);
    }

    #[test]
    fn a_run_that_never_reports_an_end_stops_blocking_after_two_hours() {
        let mut book = ScheduleBook::default();
        let item = create_in_book(
            &mut book,
            "Hourly check",
            "every hour",
            "Check the news",
            None,
            Timestamp(0),
            &utc(),
        )
        .expect("create");
        let first = tick(&mut book, item.next_run_at, &utc());
        assert_eq!(first.fire.len(), 1);
        let stuck = first.fire[0].session_id.clone();

        let second = tick(&mut book, Timestamp(item.next_run_at.0 + HOUR_MS), &utc());
        assert_eq!(second.skipped, vec![item.id.clone()], "still running");
        assert_eq!(second.timed_out, Vec::<String>::new());

        let third = tick(
            &mut book,
            Timestamp(item.next_run_at.0 + MAX_RUN_MS),
            &utc(),
        );
        assert_eq!(third.timed_out, vec![stuck.clone()]);
        assert_eq!(third.fire.len(), 1, "the task runs again");
        assert!(third.changed());
        let closed = book
            .runs
            .iter()
            .find(|run| run.session_id == stuck)
            .expect("stuck run");
        assert_eq!(closed.outcome, Some(RunOutcome::Failed));
        assert!(
            closed
                .error
                .as_deref()
                .is_some_and(|why| why.contains("two hours")),
            "{closed:?}"
        );
        assert!(
            !tick(
                &mut book,
                Timestamp(item.next_run_at.0 + MAX_RUN_MS),
                &utc()
            )
            .changed()
        );
    }

    #[test]
    fn a_clock_change_keeps_the_wall_clock_time() {
        let mut book = ScheduleBook::default();
        let now = Timestamp(0);
        let daily = create_in_book(
            &mut book,
            "Brief",
            "every day at 9",
            "Brief me",
            None,
            now,
            &fixed(60),
        )
        .expect("daily");
        let hourly = create_in_book(
            &mut book,
            "Ping",
            "every 4 hours",
            "Ping",
            None,
            now,
            &fixed(60),
        )
        .expect("hourly");
        assert!(book.follow_zone(&utc(), now));
        assert!(!book.follow_zone(&utc(), now), "already in this zone");
        let moved = &book.schedules[0];
        assert_eq!(moved.tz_offset_minutes, 0);
        assert_eq!(moved.next_run_at, Timestamp(daily.next_run_at.0 + HOUR_MS));
        let wall = civil_clock(moved.next_run_at, &utc());
        assert_eq!((wall.hour, wall.minute), (9, 0));
        assert_eq!(book.schedules[1].next_run_at, hourly.next_run_at);
    }

    #[test]
    fn far_off_runs_show_a_date_and_startup_says_why_runs_ended() {
        let mut book = ScheduleBook::default();
        let item = create_in_book(
            &mut book,
            "Renew",
            "in 30 days",
            "Renew",
            None,
            Timestamp(0),
            &utc(),
        )
        .expect("create");
        assert_eq!(item.cadence_label(), "Once, in 30 days");
        assert_eq!(item.next_run_label(Timestamp(0), &utc()), "31 Jan at 0:00");
        assert_eq!(civil_date(0), "1 Jan");
        assert_eq!(civil_date(20_000), "4 Oct");
        assert_eq!(civil_date(11_016), "29 Feb");

        let _ = run_now_in_book(&mut book, &item.id, None, Timestamp(1)).expect("run");
        assert!(fail_stale_runs(&mut book, Timestamp(2)));
        assert_eq!(book.runs[0].error.as_deref(), Some(CLOSED_REASON));
    }

    #[test]
    fn every_label_reads_back_as_the_same_cadence() {
        // Shared group schedules carry the label, and "Add to my schedules" parses it.
        for cadence in [
            ScheduleCadence::Daily { hour: 9, minute: 0 },
            ScheduleCadence::Daily {
                hour: 21,
                minute: 45,
            },
            ScheduleCadence::Weekdays { hour: 7, minute: 5 },
            ScheduleCadence::Weekly {
                weekday: Weekday::Sunday,
                hour: 0,
                minute: 30,
            },
            ScheduleCadence::EveryHours { hours: 1 },
            ScheduleCadence::EveryHours { hours: 12 },
            ScheduleCadence::Once { delay_ms: 0 },
            ScheduleCadence::Once {
                delay_ms: MINUTE_MS,
            },
            ScheduleCadence::Once {
                delay_ms: 45 * MINUTE_MS,
            },
            ScheduleCadence::Once { delay_ms: HOUR_MS },
            ScheduleCadence::Once {
                delay_ms: 3 * DAY_MS,
            },
        ] {
            let label = cadence.label();
            assert_eq!(parse(&label), cadence, "{label}");
        }
        assert_eq!(parse("Once"), ScheduleCadence::Once { delay_ms: 0 });
        assert!(parse_cadence("twice a day", Timestamp(0), &utc()).is_err());
        assert_eq!(
            parse("once a week on monday"),
            ScheduleCadence::Weekly {
                weekday: Weekday::Monday,
                hour: 9,
                minute: 0
            }
        );
    }

    #[test]
    fn an_open_message_run_is_never_closed_so_it_cannot_send_twice() {
        let mut book = ScheduleBook::default();
        let item = create_in_book(
            &mut book,
            "Hourly hello",
            "every hour",
            "Say hello to the group",
            Some(ScheduledSend {
                channel: ChannelKind::WhatsApp,
                recipient: "+44 7347 529758".into(),
                text: "hello".into(),
            }),
            Timestamp(0),
            &utc(),
        )
        .expect("create");
        assert_eq!(tick(&mut book, item.next_run_at, &utc()).fire.len(), 1);
        let later = tick(
            &mut book,
            Timestamp(item.next_run_at.0 + 3 * HOUR_MS),
            &utc(),
        );
        assert_eq!(later.timed_out, Vec::<String>::new());
        assert_eq!(
            later.fire,
            Vec::new(),
            "no second send while the first is open"
        );
        assert_eq!(later.skipped, vec![item.id]);
    }

    #[test]
    fn a_task_that_starts_with_a_skill_fires_as_written() {
        assert_eq!(
            fire_prompt("Brief", "Say hello"),
            "[Schedule: Brief] Say hello"
        );
        assert_eq!(
            fire_prompt("News", "  /web-search top headlines"),
            "/web-search top headlines"
        );
        let mut book = ScheduleBook::default();
        create_in_book(
            &mut book,
            "News",
            "every hour",
            "/web-search top headlines",
            None,
            Timestamp(0),
            &utc(),
        )
        .expect("create");
        let effect = tick(&mut book, Timestamp(2 * 3_600_000), &utc());
        assert_eq!(effect.fire[0].prompt, "/web-search top headlines");
    }

    #[test]
    fn a_skill_that_cannot_run_alone_is_refused_in_plain_words() {
        let catalog = crate::skills::SkillCatalog::new(crate::skills::builtin_skills())
            .expect("built-in skills");
        for fine in [
            "Give me a short briefing",
            "/web-search top headlines",
            "/home/me/notes.txt needs a summary",
        ] {
            assert_eq!(check_scheduled_skill(&catalog, fine), Ok(()), "{fine}");
        }
        let unknown = check_scheduled_skill(&catalog, "/no-such-skill tidy up")
            .expect_err("unknown")
            .0;
        assert!(
            unknown.contains("Unknown skill /no-such-skill"),
            "{unknown}"
        );
        let page = check_scheduled_skill(&catalog, "/schedules")
            .expect_err("page")
            .0;
        assert!(page.contains("opens a page"), "{page}");
        assert_eq!(
            check_scheduled_skill(&catalog, "/team plan this week's meals"),
            Ok(()),
            "the team does the work, so this can run by itself"
        );
        let empty = check_scheduled_skill(&catalog, "/team")
            .expect_err("empty")
            .0;
        assert!(empty.contains("Say what your team should do"), "{empty}");
    }

    /// A message reaches someone else, so it is not sent long after its time.
    /// A prompt run still catches up once, as before.
    #[test]
    fn a_message_more_than_an_hour_late_is_not_sent_but_a_prompt_still_catches_up() {
        const HOUR: i64 = 3_600_000;
        let send = || {
            Some(ScheduledSend {
                channel: ChannelKind::WhatsApp,
                recipient: "+971500000000".into(),
                text: "Good morning".into(),
            })
        };
        let mut book = ScheduleBook::default();
        for (name, cadence, send) in [
            ("Greeting", "every day at 9", send()),
            ("One greeting", "in 1 minute", send()),
            ("Briefing", "every day at 9", None),
        ] {
            create_in_book(
                &mut book,
                name,
                cadence,
                "Good morning",
                send,
                Timestamp(0),
                &utc(),
            )
            .expect("create");
        }
        // Sovra was closed at 9:00 and opened at 10:30.
        let late = Timestamp(10 * HOUR + 30 * 60_000);
        let effect = tick(&mut book, late, &utc());
        assert_eq!(effect.fire.len(), 1, "only the prompt catches up");
        assert_eq!(effect.fire[0].name, "Briefing");
        assert_eq!(effect.too_late.len(), 2);
        assert!(effect.changed());
        let missed: Vec<_> = book
            .runs
            .iter()
            .filter(|run| run.error.as_deref() == Some(TOO_LATE_REASON))
            .collect();
        assert_eq!(missed.len(), 2);
        assert!(
            missed
                .iter()
                .all(|run| run.outcome == Some(RunOutcome::Failed))
        );
        let greeting = &book.schedules[0];
        assert_eq!(greeting.status, ScheduleStatus::Active);
        assert_eq!(greeting.next_run_at, Timestamp(33 * HOUR), "tomorrow at 9");
        assert_eq!(
            book.schedules[1].status,
            ScheduleStatus::Paused,
            "one-off is done"
        );

        // Within the hour (a laptop that slept through 9:00) it still goes out.
        let mut book = ScheduleBook::default();
        create_in_book(
            &mut book,
            "Greeting",
            "every day at 9",
            "Hi",
            send(),
            Timestamp(0),
            &utc(),
        )
        .expect("create");
        let effect = tick(&mut book, Timestamp(9 * HOUR + 59 * 60_000), &utc());
        assert_eq!(effect.fire.len(), 1);
        assert_eq!(effect.too_late, Vec::<String>::new());
    }

    /// Regression: "9.30 pm" was saved as 9:30 in the morning, because a
    /// separate "pm" was only joined to a time written with a colon.
    #[test]
    fn a_time_written_with_a_dot_keeps_its_pm() {
        let daily = |hour, minute| ScheduleCadence::Daily { hour, minute };
        assert_eq!(parse("every day at 9.30 pm"), daily(21, 30));
        assert_eq!(parse("every day at 4.15 pm"), daily(16, 15));
        assert_eq!(parse("every day at 9.30pm"), daily(21, 30));
        assert_eq!(parse("every day at 9.30 p.m."), daily(21, 30));
        assert_eq!(parse("every day at 7.45 am"), daily(7, 45));
        assert_eq!(parse("every day at 9.30"), daily(9, 30));
        assert_eq!(parse("every day at 9:30."), daily(9, 30));
    }

    /// Regression: "12 midnight" and "every night at 12" were read as noon.
    #[test]
    fn twelve_at_night_is_midnight_and_twelve_alone_is_noon() {
        let daily = |hour, minute| ScheduleCadence::Daily { hour, minute };
        assert_eq!(parse("every day at 12 midnight"), daily(0, 0));
        assert_eq!(parse("every night at 12"), daily(0, 0));
        assert_eq!(parse("nightly at 12"), daily(0, 0));
        assert_eq!(parse("every night at 12:30"), daily(0, 30));
        assert_eq!(parse("nightly at 10"), daily(22, 0));
        assert_eq!(parse("every day at 12 noon"), daily(12, 0));
        assert_eq!(parse("every day at 12"), daily(12, 0));
        assert_eq!(parse("every day at 12am"), daily(0, 0));
        assert_eq!(parse("every day at 12pm"), daily(12, 0));
        assert_eq!(parse("every night at 12pm"), daily(12, 0), "as written");

        // A Friday, 22:00 in Dubai: "tonight at 12" is the coming midnight.
        let friday = 20_000;
        let tz = fixed(240);
        let now = from_civil(friday, 22, 0, &tz);
        let once_at = |phrase: &str| match parse_cadence(phrase, now, &tz) {
            Ok(ScheduleCadence::OnceAt { at }) => tz.instant(at),
            other => panic!("{phrase} became {other:?}"),
        };
        let coming_midnight = from_civil(friday + 1, 0, 0, &tz);
        assert_eq!(once_at("tonight at 12"), coming_midnight);
        assert_eq!(once_at("tonight at midnight"), coming_midnight);
        assert_eq!(once_at("today at midnight"), coming_midnight);
        assert_eq!(
            once_at("tonight at 12:30"),
            from_civil(friday + 1, 0, 30, &tz)
        );
        assert_eq!(
            once_at("tomorrow night at 12"),
            from_civil(friday + 2, 0, 0, &tz)
        );
        assert_eq!(once_at("tonight at 11"), from_civil(friday, 23, 0, &tz));
        assert!(
            parse_cadence("today at 12", now, &tz).is_err(),
            "noon today has passed"
        );
    }

    /// Regression: "Mondays and Fridays" ran on Mondays only, and "every day
    /// except Sunday" ran on Sundays only. Sovra cannot follow these, so it says so.
    #[test]
    fn several_days_or_a_day_left_out_are_refused_not_guessed() {
        for phrase in [
            "Mondays and Fridays at 9",
            "Tuesdays and Thursdays",
            "every monday, wednesday and friday at 8",
            "every day except Sunday",
            "every day except sundays at 9",
            "every day but not Saturday",
            "daily other than Sunday",
            "every day apart from Friday",
            "weekdays except Friday",
            "weekdays and Saturdays at 10",
            "next Monday and Friday at 9",
        ] {
            let refused = parse_cadence(phrase, Timestamp(0), &utc());
            assert!(refused.is_err(), "{phrase} became {refused:?}");
        }
        let several = parse_cadence("Mondays and Fridays at 9", Timestamp(0), &utc())
            .expect_err("several days");
        assert!(several.0.contains("one task for each day"), "{several}");
        let except =
            parse_cadence("every day except Sunday", Timestamp(0), &utc()).expect_err("except");
        assert!(except.0.contains("skip"), "{except}");
        assert_eq!(
            parse("mondays and mondays at 9"),
            ScheduleCadence::Weekly {
                weekday: Weekday::Monday,
                hour: 9,
                minute: 0
            },
            "one day said twice is still one day"
        );
    }

    const NEW_YORK: &str = "EST5EDT,M3.2.0,M11.1.0";
    const LONDON: &str = "GMT0BST,M3.5.0/1,M10.5.0";
    const SYDNEY: &str = "AEST-10AEDT,M10.1.0,M4.1.0/3";
    const KOLKATA: &str = "IST-5:30";
    const LORD_HOWE: &str = "<+1030>-10:30<+11>-11,M10.1.0,M4.1.0";
    const DUBAI_RULES: &str = "<+04>-4";

    fn daily_task(book: &mut ScheduleBook, cadence: &str, now: Timestamp, zone: &LocalZone) {
        create_in_book(book, cadence, cadence, "Hi", None, now, zone).expect("create");
    }

    /// Ticks at `at` and finishes what fired. Returns how many fired.
    fn run_at(book: &mut ScheduleBook, at: Timestamp, zone: &LocalZone) -> usize {
        let effect = tick(book, at, zone);
        for fire in &effect.fire {
            complete_run(book, &fire.session_id, true, None, at);
        }
        effect.fire.len()
    }

    /// New York springs forward at 02:00 on 8 March 2026: 02:30 never
    /// happens. The task runs at the first moment after the gap, 03:00, and is
    /// not skipped; the next day it is back at 02:30.
    #[test]
    fn a_time_the_clocks_skip_runs_straight_after_the_gap() {
        let zone = rules(NEW_YORK);
        let mut book = ScheduleBook::default();
        daily_task(
            &mut book,
            "every day at 2:30",
            utc_at(2026, 3, 7, 17, 0),
            &zone,
        );
        let jump = utc_at(2026, 3, 8, 7, 0);
        assert_eq!(book.schedules[0].next_run_at, jump, "03:00 EDT");
        assert_eq!(run_at(&mut book, Timestamp(jump.0 - 1), &zone), 0);
        assert_eq!(run_at(&mut book, jump, &zone), 1);
        assert_eq!(
            book.schedules[0].next_run_at,
            utc_at(2026, 3, 9, 6, 30),
            "02:30 EDT the next day"
        );
    }

    /// New York falls back at 02:00 on 1 November 2026: 01:30 happens twice.
    /// The task runs once, at the first, even when Sovra only wakes during the
    /// second.
    #[test]
    fn a_time_that_happens_twice_runs_once_at_the_first() {
        let zone = rules(NEW_YORK);
        let created = utc_at(2026, 10, 31, 16, 0);
        let first = utc_at(2026, 11, 1, 5, 30);
        let second = utc_at(2026, 11, 1, 6, 30);
        let next_day = utc_at(2026, 11, 2, 6, 30);

        let mut book = ScheduleBook::default();
        daily_task(&mut book, "every day at 1:30", created, &zone);
        assert_eq!(book.schedules[0].next_run_at, first, "01:30 EDT");
        assert_eq!(run_at(&mut book, first, &zone), 1);
        assert_eq!(
            run_at(&mut book, second, &zone),
            0,
            "not again at 01:30 EST"
        );
        assert_eq!(book.schedules[0].next_run_at, next_day);

        // Asleep through the first 01:30; it catches up once in the second hour.
        let mut book = ScheduleBook::default();
        daily_task(&mut book, "every day at 1:30", created, &zone);
        assert_eq!(run_at(&mut book, utc_at(2026, 11, 1, 6, 20), &zone), 1);
        assert_eq!(run_at(&mut book, second, &zone), 0);
        assert_eq!(book.schedules[0].next_run_at, next_day);
    }

    /// London's clocks change on a Sunday; a Monday 9:00 task is 9:00 on the
    /// wall on both sides of it, worked out before the change happens.
    #[test]
    fn a_weekly_task_keeps_its_time_across_daylight_saving() {
        let zone = rules(LONDON);
        let mut book = ScheduleBook::default();
        daily_task(&mut book, "Mondays at 9", utc_at(2026, 3, 27, 12, 0), &zone);
        assert_eq!(
            book.schedules[0].next_run_at,
            utc_at(2026, 3, 30, 8, 0),
            "9:00 BST is 08:00 UTC"
        );
        assert_eq!(run_at(&mut book, utc_at(2026, 3, 30, 8, 0), &zone), 1);
        assert_eq!(book.schedules[0].next_run_at, utc_at(2026, 4, 6, 8, 0));

        let mut book = ScheduleBook::default();
        daily_task(
            &mut book,
            "Mondays at 9",
            utc_at(2026, 10, 23, 12, 0),
            &zone,
        );
        assert_eq!(
            book.schedules[0].next_run_at,
            utc_at(2026, 10, 26, 9, 0),
            "9:00 GMT after the clocks go back"
        );
    }

    /// "Tomorrow at 9" set the evening before the clocks change runs at 9:00
    /// by the new clock, even when Sovra is closed over the change: the saved
    /// task is read back later and nothing has to notice the change.
    #[test]
    fn a_one_off_across_daylight_saving_runs_at_its_clock_time_after_a_restart() {
        let zone = rules(LONDON);
        let mut book = ScheduleBook::default();
        let now = utc_at(2026, 3, 28, 20, 0);
        let item = create_in_book(&mut book, "Call", "tomorrow at 9", "Call", None, now, &zone)
            .expect("create");
        let nine_bst = utc_at(2026, 3, 29, 8, 0);
        assert_eq!(item.next_run_at, nine_bst);
        assert_eq!(item.next_run_label(now, &zone), "Tomorrow at 9:00");
        let monday = create_in_book(
            &mut book,
            "Bins",
            "next Monday at 9",
            "Bins",
            None,
            now,
            &zone,
        )
        .expect("create");
        assert_eq!(monday.next_run_at, utc_at(2026, 3, 30, 8, 0));

        // Closed overnight; opened again after the change.
        let saved = serde_json::to_string(&book).expect("save");
        let mut reopened: ScheduleBook = serde_json::from_str(&saved).expect("load");
        assert!(!reopened.follow_zone(&zone, now), "nothing needs moving");
        assert_eq!(run_at(&mut reopened, Timestamp(nine_bst.0 - 1), &zone), 0);
        assert_eq!(run_at(&mut reopened, nine_bst, &zone), 1);
        assert_eq!(
            run_at(&mut reopened, utc_at(2026, 3, 29, 9, 0), &zone),
            0,
            "once"
        );
    }

    /// Travelling from Dubai to London: clock-time tasks follow the new wall
    /// clock, like a phone alarm; "in 3 hours" keeps its moment.
    #[test]
    fn moving_zone_keeps_clock_times_and_delays() {
        let dubai = rules(DUBAI_RULES);
        let london = rules(LONDON);
        let now = utc_at(2026, 12, 7, 6, 0);
        let mut book = ScheduleBook::default();
        daily_task(&mut book, "every day at 9", now, &dubai);
        let tea = create_in_book(&mut book, "Tea", "in 3 hours", "Tea", None, now, &dubai)
            .expect("delay");
        let call = create_in_book(
            &mut book,
            "Call",
            "tomorrow at 18:00",
            "Call",
            None,
            now,
            &dubai,
        )
        .expect("dated");
        assert_eq!(book.schedules[0].next_run_at, utc_at(2026, 12, 8, 5, 0));
        assert_eq!(call.next_run_at, utc_at(2026, 12, 8, 14, 0));

        // 06:00 in London: today's 9:00 is still ahead and has not run.
        assert!(book.follow_zone(&london, now));
        assert_eq!(book.schedules[0].next_run_at, utc_at(2026, 12, 7, 9, 0));
        assert_eq!(
            book.schedules[0].next_run_label(now, &london),
            "Today at 9:00"
        );
        assert_eq!(book.schedules[1].next_run_at, tea.next_run_at);
        // A dated one-off keeps its date and clock time.
        assert_eq!(book.schedules[2].next_run_at, utc_at(2026, 12, 8, 18, 0));
        assert!(!book.follow_zone(&london, now), "already there");
    }

    /// Flying west in the evening: a daily 21:30 that has not run today rings
    /// at 21:30 on the new clock today, like a phone alarm.
    #[test]
    fn moving_west_runs_today_when_it_has_not_run_today() {
        let dubai = rules(DUBAI_RULES);
        let london = rules(LONDON);
        let mut book = ScheduleBook::default();
        // 21:40 in Dubai: today's 21:30 has passed there.
        daily_task(
            &mut book,
            "every day at 21:30",
            utc_at(2026, 12, 7, 17, 40),
            &dubai,
        );
        assert_eq!(book.schedules[0].next_run_at, utc_at(2026, 12, 8, 17, 30));
        // 17:40 in London: 21:30 is still ahead today.
        let now = utc_at(2026, 12, 7, 17, 40);
        assert!(book.follow_zone(&london, now));
        assert_eq!(book.schedules[0].next_run_at, utc_at(2026, 12, 7, 21, 30));
        assert_eq!(
            book.schedules[0].next_run_label(now, &london),
            "Today at 21:30"
        );
        assert!(!book.follow_zone(&london, now), "already there");
    }

    /// It never runs twice for one day on the person's clock: run at 21:30 in
    /// Dubai (17:30 in London), then moved to London, it next runs tomorrow.
    #[test]
    fn moving_west_after_todays_run_waits_for_tomorrow() {
        let dubai = rules(DUBAI_RULES);
        let london = rules(LONDON);
        let mut book = ScheduleBook::default();
        daily_task(
            &mut book,
            "every day at 21:30",
            utc_at(2026, 12, 7, 17, 0),
            &dubai,
        );
        assert_eq!(run_at(&mut book, utc_at(2026, 12, 7, 17, 30), &dubai), 1);
        assert!(book.follow_zone(&london, utc_at(2026, 12, 7, 17, 40)));
        assert_eq!(book.schedules[0].next_run_at, utc_at(2026, 12, 8, 21, 30));
    }

    /// Flying east past the time: it does not fire at once for a time that
    /// has already gone on the new clock; it runs at the next one.
    #[test]
    fn moving_east_past_the_time_runs_at_the_next_one() {
        let dubai = rules(DUBAI_RULES);
        let london = rules(LONDON);
        let mut book = ScheduleBook::default();
        daily_task(
            &mut book,
            "every day at 21:30",
            utc_at(2026, 12, 7, 17, 0),
            &london,
        );
        assert_eq!(book.schedules[0].next_run_at, utc_at(2026, 12, 7, 21, 30));
        // 21:40 in Dubai.
        let now = utc_at(2026, 12, 7, 17, 40);
        assert!(book.follow_zone(&dubai, now));
        assert_eq!(book.schedules[0].next_run_at, utc_at(2026, 12, 8, 17, 30));
        assert_eq!(run_at(&mut book, now, &dubai), 0, "nothing fires at once");
    }

    /// Closed through a run and opened in another zone: the run was really
    /// missed (its moment has passed), so it catches up once, as with no
    /// move; the next run is on the new clock and not twice that day.
    #[test]
    fn a_run_missed_while_closed_still_catches_up_after_a_move() {
        let dubai = rules(DUBAI_RULES);
        let london = rules(LONDON);
        // Daily 9:00 London; closed through 09:00, opened at 11:00 (15:00 in Dubai).
        let mut book = ScheduleBook::default();
        daily_task(
            &mut book,
            "every day at 9",
            utc_at(2026, 12, 6, 20, 0),
            &london,
        );
        let opened = utc_at(2026, 12, 7, 11, 0);
        book.follow_zone(&dubai, opened);
        assert_eq!(run_at(&mut book, opened, &dubai), 1, "the missed run, once");
        assert_eq!(
            run_at(&mut book, Timestamp(opened.0 + MINUTE_MS), &dubai),
            0
        );
        assert_eq!(book.schedules[0].next_run_at, utc_at(2026, 12, 8, 5, 0));

        // Daily 21:30 London; opened at 05:00 on the 8th in Dubai. The
        // catch-up runs on Dubai's 8th, so Dubai's 21:30 that day is skipped.
        let mut book = ScheduleBook::default();
        daily_task(
            &mut book,
            "every day at 21:30",
            utc_at(2026, 12, 7, 12, 0),
            &london,
        );
        let opened = utc_at(2026, 12, 8, 1, 0);
        book.follow_zone(&dubai, opened);
        assert_eq!(run_at(&mut book, opened, &dubai), 1, "the missed run, once");
        assert_eq!(book.schedules[0].next_run_at, utc_at(2026, 12, 9, 17, 30));
    }

    /// A catch-up is the missed day's run, not the day it fired on: closed
    /// through Monday's 9:00 and opened Tuesday at 8:00, Monday's run catches
    /// up and Tuesday's 9:00 still runs, once.
    #[test]
    fn a_catch_up_is_the_missed_days_run() {
        let mut book = ScheduleBook::default();
        daily_task(&mut book, "every day at 9", Timestamp(0), &utc());
        // Closed through 09:00 on 1 January; opened at 08:00 on the 2nd.
        let opened = utc_at(1970, 1, 2, 8, 0);
        assert_eq!(run_at(&mut book, opened, &utc()), 1, "the missed run, once");
        assert_eq!(book.schedules[0].next_run_at, utc_at(1970, 1, 2, 9, 0));
        assert_eq!(run_at(&mut book, utc_at(1970, 1, 2, 9, 0), &utc()), 1);
        assert_eq!(run_at(&mut book, utc_at(1970, 1, 2, 9, 1), &utc()), 0);
        assert_eq!(book.schedules[0].next_run_at, utc_at(1970, 1, 3, 9, 0));
    }

    /// A timed message closed through by more than an hour, then opened in
    /// another zone, is marked missed and not sent, as with no move.
    #[test]
    fn a_late_message_after_a_move_is_marked_missed_not_sent() {
        let dubai = rules(DUBAI_RULES);
        let london = rules(LONDON);
        let mut book = ScheduleBook::default();
        create_in_book(
            &mut book,
            "Greeting",
            "every day at 9",
            "Good morning",
            Some(ScheduledSend {
                channel: ChannelKind::WhatsApp,
                recipient: "+971500000000".into(),
                text: "Good morning".into(),
            }),
            utc_at(2026, 12, 6, 20, 0),
            &london,
        )
        .expect("create");
        let opened = utc_at(2026, 12, 7, 11, 0);
        book.follow_zone(&dubai, opened);
        let effect = tick(&mut book, opened, &dubai);
        assert!(effect.fire.is_empty(), "not sent");
        assert_eq!(effect.too_late.len(), 1);
        assert_eq!(book.schedules[0].next_run_at, utc_at(2026, 12, 8, 5, 0));
    }

    /// Weekly tasks follow the same rule: Mondays at 9, moved west on a
    /// Monday morning, run this Monday unless they already ran today.
    #[test]
    fn a_weekly_task_moves_the_same_way() {
        let dubai = rules(DUBAI_RULES);
        let london = rules(LONDON);
        // Monday 7 December, 10:00 in Dubai: this Monday's 9:00 has passed.
        let created = utc_at(2026, 12, 7, 6, 0);
        let mut fresh = ScheduleBook::default();
        daily_task(&mut fresh, "Mondays at 9", created, &dubai);
        assert_eq!(fresh.schedules[0].next_run_at, utc_at(2026, 12, 14, 5, 0));
        assert!(fresh.follow_zone(&london, created));
        assert_eq!(fresh.schedules[0].next_run_at, utc_at(2026, 12, 7, 9, 0));

        let mut ran = ScheduleBook::default();
        daily_task(&mut ran, "Mondays at 9", utc_at(2026, 12, 7, 4, 0), &dubai);
        assert_eq!(run_at(&mut ran, utc_at(2026, 12, 7, 5, 0), &dubai), 1);
        assert!(ran.follow_zone(&london, created));
        assert_eq!(ran.schedules[0].next_run_at, utc_at(2026, 12, 14, 9, 0));
    }

    /// A book saved before zones were kept has only a fixed offset per task.
    /// It loads, its clock-time tasks are placed in the person's zone, a run
    /// missed while closed catches up exactly once, and delays keep their moment.
    #[test]
    fn an_older_book_with_only_offsets_moves_to_the_zone_without_losing_runs() {
        let missed = utc_at(2026, 12, 7, 3, 0);
        let brief = utc_at(2026, 12, 8, 5, 0);
        let tea = utc_at(2026, 12, 7, 9, 0);
        let old = format!(
            r#"{{"schedules":[
              {{"id":"sched-1","name":"Brief","cadence":{{"daily":{{"hour":9,"minute":0}}}},
                "prompt":"Brief me","status":"active","created_at":0,
                "next_run_at":{brief},"tz_offset_minutes":240}},
              {{"id":"sched-2","name":"Tea","cadence":{{"once":{{"delay_ms":10800000}}}},
                "prompt":"Tea","status":"active","created_at":0,
                "next_run_at":{tea},"tz_offset_minutes":240}},
              {{"id":"sched-3","name":"Walk","cadence":{{"daily":{{"hour":7,"minute":0}}}},
                "prompt":"Walk","status":"active","created_at":0,
                "next_run_at":{missed},"tz_offset_minutes":240}}
            ],"runs":[],"next_seq":3}}"#,
            brief = brief.0,
            tea = tea.0,
            missed = missed.0,
        );
        let mut book: ScheduleBook = serde_json::from_str(&old).expect("an older book loads");
        let dubai = rules(DUBAI_RULES);
        book.follow_zone(&dubai, utc_at(2026, 12, 7, 6, 0));
        assert_eq!(
            book.schedules[0].due_local,
            Some(LocalTime::new(date(2026, 12, 8), 9, 0))
        );
        assert_eq!(book.schedules[0].next_run_at, brief);
        assert_eq!(book.schedules[1].due_local, None);
        assert_eq!(book.schedules[1].next_run_at, tea);

        let now = utc_at(2026, 12, 7, 6, 0);
        assert_eq!(run_at(&mut book, now, &dubai), 1, "the missed walk, once");
        assert_eq!(run_at(&mut book, Timestamp(now.0 + MINUTE_MS), &dubai), 0);
        assert_eq!(book.schedules[2].next_run_at, utc_at(2026, 12, 8, 3, 0));

        book.follow_zone(&rules(LONDON), Timestamp(now.0 + MINUTE_MS));
        // The brief has not run today: 9:00 London today. The walk ran this
        // morning (London's 7 December too), so it waits for tomorrow.
        assert_eq!(book.schedules[0].next_run_at, utc_at(2026, 12, 7, 9, 0));
        assert_eq!(book.schedules[1].next_run_at, tea);
        assert_eq!(book.schedules[2].next_run_at, utc_at(2026, 12, 8, 7, 0));
    }

    /// Sydney's daylight saving starts in October and ends in April.
    #[test]
    fn southern_hemisphere_daylight_saving_is_followed() {
        let zone = rules(SYDNEY);
        let mut book = ScheduleBook::default();
        daily_task(
            &mut book,
            "every day at 9",
            utc_at(2026, 10, 3, 0, 0),
            &zone,
        );
        assert_eq!(
            book.schedules[0].next_run_at,
            utc_at(2026, 10, 3, 22, 0),
            "9:00 AEDT on 4 October"
        );
        let mut book = ScheduleBook::default();
        daily_task(&mut book, "every day at 9", utc_at(2026, 4, 4, 0, 0), &zone);
        assert_eq!(
            book.schedules[0].next_run_at,
            utc_at(2026, 4, 4, 23, 0),
            "9:00 AEST on 5 April"
        );
    }

    /// Kolkata is UTC+5:30 all year; Lord Howe Island moves by half an hour.
    #[test]
    fn half_hour_zones_and_half_hour_daylight_saving() {
        let mut book = ScheduleBook::default();
        daily_task(
            &mut book,
            "every day at 9",
            utc_at(2026, 12, 7, 0, 0),
            &rules(KOLKATA),
        );
        assert_eq!(book.schedules[0].next_run_at, utc_at(2026, 12, 7, 3, 30));

        let zone = rules(LORD_HOWE);
        let mut book = ScheduleBook::default();
        let now = utc_at(2026, 10, 3, 0, 0);
        daily_task(&mut book, "every day at 2:15", now, &zone);
        daily_task(&mut book, "every day at 9", now, &zone);
        assert_eq!(
            book.schedules[0].next_run_at,
            utc_at(2026, 10, 3, 15, 30),
            "02:15 is skipped (02:00 → 02:30); it runs at 02:30"
        );
        assert_eq!(
            book.schedules[1].next_run_at,
            utc_at(2026, 10, 3, 22, 0),
            "9:00 at +11"
        );
    }

    /// A dated one-off's label names its date, and reads back as the same task.
    #[test]
    fn a_dated_one_off_says_its_date_and_a_date_can_be_written() {
        let zone = rules(DUBAI_RULES);
        let now = utc_at(2026, 12, 7, 6, 0);
        let dated = parse_cadence("tomorrow at 9", now, &zone).expect("dated");
        assert_eq!(dated.label(), "Once, on 8 Dec at 9:00");
        assert_eq!(parse_cadence(&dated.label(), now, &zone), Ok(dated));
        let christmas = ScheduleCadence::OnceAt {
            at: LocalTime::new(date(2026, 12, 25), 9, 0),
        };
        for phrase in ["on 25 Dec", "25th of December at 9am", "Dec 25 at 9"] {
            assert_eq!(parse_cadence(phrase, now, &zone), Ok(christmas), "{phrase}");
        }
        assert_eq!(
            parse_cadence("on 1 Jan at 10", now, &zone),
            Ok(ScheduleCadence::OnceAt {
                at: LocalTime::new(date(2027, 1, 1), 10, 0)
            }),
            "a date already gone this year is next year's"
        );
        assert!(parse_cadence("on 31 Apr", now, &zone).is_err());
    }

    /// Regression (12.1): the page path had no limits; only the helper tool did.
    #[test]
    fn a_book_refuses_more_tasks_than_its_limit_and_overlong_text() {
        let mut book = ScheduleBook::default();
        let now = Timestamp(0);
        for index in 0..MAX_SCHEDULES {
            create_in_book(
                &mut book,
                &format!("Task {index}"),
                "daily",
                "Hi",
                None,
                now,
                &utc(),
            )
            .expect("under the limit");
        }
        let full = create_in_book(&mut book, "One more", "daily", "Hi", None, now, &utc())
            .expect_err("the book is full");
        assert!(full.to_string().contains("100 tasks"), "{full}");
        assert_eq!(book.schedules.len(), MAX_SCHEDULES);

        let mut book = ScheduleBook::default();
        let long_name = "n".repeat(MAX_SCHEDULE_NAME_CHARS + 1);
        assert!(create_in_book(&mut book, &long_name, "daily", "Hi", None, now, &utc()).is_err());
        let long_prompt = "p".repeat(MAX_SCHEDULE_PROMPT_CHARS + 1);
        assert!(create_in_book(&mut book, "Ok", "daily", &long_prompt, None, now, &utc()).is_err());
        let widest = "é".repeat(MAX_SCHEDULE_NAME_CHARS);
        create_in_book(&mut book, &widest, "daily", "Hi", None, now, &utc())
            .expect("the limit counts characters, not bytes");
        assert_eq!(book.schedules.len(), 1);
    }

    /// Regression (12.1): a helper could switch a paused message task back on.
    #[test]
    fn a_helper_may_not_resume_a_task_that_sends_a_message() {
        let mut book = ScheduleBook::default();
        let now = Timestamp(0);
        let send = one_off_send(&mut book, "in 2 hours", now);
        let plain = create_in_book(
            &mut book,
            "News",
            "daily",
            "Tell me the news",
            None,
            now,
            &utc(),
        )
        .expect("create");
        assert!(check_helper_may_resume(&book, &send.id).is_err());
        assert!(check_helper_may_resume(&book, &plain.id).is_ok());
        assert!(check_helper_may_resume(&book, "gone").is_ok());
    }
}
