//! Local automations: one-shot delays, repeating cadence, next-run, and ticks.
//!
//! Pure and clock-free. Callers supply [`Timestamp`] and a timezone offset in
//! minutes east of UTC. The runtime owns sleeping, persistence, and dispatch.

use serde::{Deserialize, Serialize};

use crate::chat_history::format_relative_time;
use crate::communications::{
    concrete_scheduled_recipient, resolve_scheduled_group, validate_message,
};
use crate::connections::{ChannelKind, SyncedGroup};
use crate::memory::Timestamp;
use crate::people::PeopleBook;
use crate::web_search::{RankedSearch, SearchHit};

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;
const MAX_RUNS: usize = 200;
const SERIES_DONE: &str =
    "Every message in this set has already been sent. Create a new task to send more.";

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
    /// Shorter repeats ("every 10 minutes"). Never less than one minute.
    EveryMinutes {
        minutes: u32,
    },
    /// Repeats every `every_ms` from the moment the job is saved, and does not
    /// send once `window_ms` has passed. The first send is due immediately.
    EveryFor {
        every_ms: i64,
        window_ms: i64,
    },
    /// A single fire `delay_ms` after next-run is computed. `0` means soon.
    Once {
        delay_ms: i64,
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
            Self::EveryMinutes { minutes: 1 } => "Every minute".to_owned(),
            Self::EveryMinutes { minutes } => format!("Every {minutes} minutes"),
            Self::EveryFor {
                every_ms,
                window_ms,
            } => {
                format!(
                    "Every {} for {}",
                    span_label(every_ms),
                    span_label(window_ms)
                )
            }
            Self::Once { delay_ms } => once_label(delay_ms),
        }
    }

    fn is_one_shot(self) -> bool {
        matches!(self, Self::Once { .. })
    }

    /// Fixed gap between turns. `None` for clock times, which follow the calendar.
    fn step_ms(self) -> Option<i64> {
        match self {
            Self::EveryHours { hours } => Some(i64::from(hours.max(1)) * HOUR_MS),
            Self::EveryMinutes { minutes } => Some(i64::from(minutes.max(1)) * MINUTE_MS),
            Self::EveryFor { every_ms, .. } => Some(every_ms.max(MINUTE_MS)),
            Self::Daily { .. }
            | Self::Weekdays { .. }
            | Self::Weekly { .. }
            | Self::Once { .. } => None,
        }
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
    /// Remaining confirmed texts, in order. Each dispatched attempt rotates the
    /// next text into `text`, independently of the bounded run history.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<String>,
    /// A series: each text goes out once, in order, and the task stops after the
    /// last. Without it the texts take turns for as long as the task is on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stop_after_last: bool,
}

impl ScheduledSend {
    /// Messages of a series that have not gone out yet. `None` for texts that
    /// repeat, which never run out.
    pub fn remaining(&self) -> Option<usize> {
        self.stop_after_last
            .then(|| self.alternatives.len() + usize::from(!self.text.is_empty()))
    }
}

/// A confirmed search whose findings are written when the job fires.
///
/// The query is saved. The message is not frozen here. `recipient` is a saved
/// person's name, `person:<id>`, a group name, or an exact group id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchRequest {
    pub channel: ChannelKind,
    pub recipient: String,
    pub query: String,
}

/// Saved search-then-send.
///
/// `recipient` is one `WhatsApp` group id, or `person:<id>` for one saved person.
/// A person job sends one new finding each time it fires and remembers that
/// finding in [`Self::sent`] so a later fire does not repeat it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchSend {
    pub channel: ChannelKind,
    pub recipient: String,
    pub query: String,
    /// Findings this job has already sent, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sent: Vec<String>,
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
    pub next_run_at: Timestamp,
    pub tz_offset_minutes: i32,
}

impl ScheduleItem {
    /// The cadence in plain words. A series also says how many messages are left.
    pub fn cadence_label(&self) -> String {
        let label = self.cadence.label();
        match self.send.as_ref().and_then(ScheduledSend::remaining) {
            None => label,
            Some(0) => format!("{label} · all sent"),
            Some(1) => format!("{label} · 1 message left"),
            Some(left) => format!("{label} · {left} messages left"),
        }
    }

    pub fn next_run_label(&self, now: Timestamp) -> String {
        if self.status == ScheduleStatus::Paused {
            return "Paused".to_owned();
        }
        if self.next_run_at.0 <= now.0 {
            return "Due now".to_owned();
        }
        let next = civil_clock(self.next_run_at, self.tz_offset_minutes);
        let today = civil_clock(now, self.tz_offset_minutes);
        if next.days == today.days {
            format!("Today at {}", clock(next.hour, next.minute))
        } else if next.days == today.days + 1 {
            format!("Tomorrow at {}", clock(next.hour, next.minute))
        } else {
            format!(
                "{} at {}",
                Weekday::from_unix_days(next.days).label(),
                clock(next.hour, next.minute)
            )
        }
    }

    pub fn last_result_label(&self, runs: &[ScheduleRun], now: Timestamp) -> String {
        let Some(run) = runs.iter().rev().find(|run| run.schedule_id == self.id) else {
            return "Never run".to_owned();
        };
        if run.finished_at.is_none() {
            return match (run.retry_at, run.error.as_deref()) {
                (Some(_), Some(reason)) => format!("Trying again soon · {reason}"),
                (Some(_), None) => "Trying again soon".to_owned(),
                (None, _) => "Running now".to_owned(),
            };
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
    /// Why a failed run didn't finish, or why a waiting one is trying again.
    /// Absent on older saved books.
    #[serde(default)]
    pub error: Option<String>,
    /// Attempts dispatched so far. `0` on books saved before retries existed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub attempt: u32,
    /// When a failed attempt goes out again. The run stays unfinished until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_at: Option<Timestamp>,
    /// The exact work of an unfinished timed send, kept so a retry or a restart
    /// repeats the same words. Cleared when the run finishes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<Box<PendingDelivery>>,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes the field by reference"
)]
fn is_zero(value: &u32) -> bool {
    *value == 0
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

    fn push_run(&mut self, run: ScheduleRun) {
        self.runs.push(run);
        let extra = self.runs.len().saturating_sub(MAX_RUNS);
        if extra > 0 {
            self.runs.drain(0..extra);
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
    /// `1` for the first try of a run; higher when a failed send goes out again.
    pub attempt: u32,
    /// The message id an unconfirmed earlier attempt used. Repeating under the
    /// same id cannot arrive twice.
    pub wire_id: Option<String>,
}

/// Result of [`tick`]: due Active jobs to fire, plus skipped overlapping ones.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TickEffect {
    pub fire: Vec<DueFire>,
    pub skipped: Vec<String>,
    /// Series whose next message waits behind one still going out.
    pub postponed: Vec<String>,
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
    /// Search when the job fires. A group gets one short summary. A saved person
    /// gets one new finding each fire.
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
    /// Runtime-only: report how a timed send's attempt ended. A failure that is
    /// worth another try keeps the run open and schedules the retry.
    FinishRun {
        session_id: String,
        outcome: AttemptOutcome,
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

    /// Takes sole charge of these schedules for this running copy of the app,
    /// until it exits. `false` means another copy already has them: this one
    /// must not fire or save, or each task would run twice and the two copies
    /// would overwrite each other's saved book.
    fn claim(&self) -> Result<bool, ScheduleError> {
        Ok(true)
    }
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
/// Delay phrases (`"in 1 minute"`, `"just once"`) are a single fire, never Daily.
pub fn parse_cadence(input: &str) -> ScheduleCadence {
    let raw = input.trim();
    if raw.is_empty() {
        return ScheduleCadence::Daily { hour: 9, minute: 0 };
    }
    let s = raw.to_ascii_lowercase();
    let s = s
        .replace(['·', ','], " ")
        .replace("gst", " ")
        .replace("utc", " ");
    let compact = collapse_ws(&s);

    if let Some(bounded) = parse_every_for(&compact) {
        return bounded;
    }
    if let Some(once) = parse_once_cadence(&compact) {
        return once;
    }
    if let Some(minutes) = parse_every_minutes(&compact) {
        return ScheduleCadence::EveryMinutes {
            minutes: minutes.clamp(1, 7 * 24 * 60),
        };
    }
    if let Some(hours) = parse_every_hours(&compact) {
        return ScheduleCadence::EveryHours {
            hours: hours.clamp(1, 168),
        };
    }
    let (hour, minute) = parse_clock(&compact).unwrap_or((9, 0));
    if let Some(weekday) = parse_weekday(&compact) {
        return ScheduleCadence::Weekly {
            weekday,
            hour,
            minute,
        };
    }
    if compact.contains("weekday") || compact.contains("workday") {
        return ScheduleCadence::Weekdays { hour, minute };
    }
    ScheduleCadence::Daily { hour, minute }
}

/// Next instant for `cadence` after `from` in the given offset.
///
/// Repeating civil cadences are strictly after `from`. A one-shot is `from`
/// plus its delay (`0` means due at `from`).
pub fn next_run_after(
    cadence: ScheduleCadence,
    tz_offset_minutes: i32,
    from: Timestamp,
) -> Timestamp {
    match cadence {
        ScheduleCadence::EveryHours { .. } | ScheduleCadence::EveryMinutes { .. } => {
            Timestamp(from.0.saturating_add(cadence.step_ms().unwrap_or(HOUR_MS)))
        }
        ScheduleCadence::EveryFor { every_ms, .. } => {
            Timestamp(from.0.saturating_add(every_ms.max(1)))
        }
        ScheduleCadence::Daily { hour, minute } => {
            next_civil_after(from, tz_offset_minutes, hour, minute, None, false)
        }
        ScheduleCadence::Weekdays { hour, minute } => {
            next_civil_after(from, tz_offset_minutes, hour, minute, None, true)
        }
        ScheduleCadence::Weekly {
            weekday,
            hour,
            minute,
        } => next_civil_after(from, tz_offset_minutes, hour, minute, Some(weekday), false),
        ScheduleCadence::Once { delay_ms } => Timestamp(from.0.saturating_add(delay_ms.max(0))),
    }
}

/// Fires due **Active** jobs, skips overlapping in-flight work, ignores **Paused**.
pub fn tick(book: &mut ScheduleBook, now: Timestamp) -> TickEffect {
    let mut effect = TickEffect::default();
    let due: Vec<String> = book
        .schedules
        .iter()
        .filter(|item| item.status == ScheduleStatus::Active && item.next_run_at.0 <= now.0)
        .map(|item| item.id.clone())
        .collect();
    for id in due {
        if let Some(item) = book.schedules.iter().find(|item| item.id == id)
            && !bounded_repeat_open(item, now)
        {
            if let Some(item) = book.schedules.iter_mut().find(|item| item.id == id) {
                item.status = ScheduleStatus::Paused;
            }
            continue;
        }
        if book.in_flight(&id) {
            // A series keeps its order and loses nothing: the next message
            // waits a turn behind the one still going out.
            if let Some(item) = book
                .schedules
                .iter_mut()
                .find(|item| item.id == id && item.send.as_ref().is_some_and(|s| s.stop_after_last))
            {
                follow_on_after_run(item, now);
                effect.postponed.push(id);
                continue;
            }
            let run_id = book.alloc_id("sched-run");
            book.push_run(ScheduleRun {
                id: run_id,
                schedule_id: id.clone(),
                session_id: String::new(),
                started_at: now,
                finished_at: Some(now),
                outcome: Some(RunOutcome::Skipped),
                error: None,
                attempt: 0,
                retry_at: None,
                pending: None,
            });
            if let Some(item) = book.schedules.iter_mut().find(|item| item.id == id) {
                follow_on_after_run(item, now);
            }
            effect.skipped.push(id);
            continue;
        }
        let Some(item) = book.schedules.iter().find(|item| item.id == id).cloned() else {
            continue;
        };
        let session_id = format!("{}-at-{}", item.id, now.0);
        let fire = due_fire(&item, session_id.clone());
        let run_id = book.alloc_id("sched-run");
        let mut pending = None;
        if let Some(item) = book.schedules.iter_mut().find(|item| item.id == id) {
            rotate_send(item);
            follow_on_after_run(item, now);
            pending = PendingDelivery::for_fire(&fire, item, now).map(Box::new);
        }
        book.push_run(ScheduleRun {
            id: run_id,
            schedule_id: item.id,
            session_id,
            started_at: now,
            finished_at: None,
            outcome: None,
            error: None,
            attempt: 1,
            retry_at: None,
            pending,
        });
        effect.fire.push(fire);
    }
    effect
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
    tz_offset_minutes: i32,
) -> Result<ScheduleItem, ScheduleError> {
    let name = name.trim();
    let prompt = prompt.trim();
    if name.is_empty() || prompt.is_empty() {
        return Err(ScheduleError(
            "Give the task a name and say what Sovra should do.".into(),
        ));
    }
    let send = match send {
        Some(send) => Some(validated_send(send)?),
        None => None,
    };
    let cadence = parse_cadence(cadence);
    if cadence.is_one_shot()
        && send
            .as_ref()
            .is_some_and(|send| send.stop_after_last && !send.alternatives.is_empty())
    {
        return Err(ScheduleError(
            "Say how far apart the messages should go, such as every 10 minutes.".into(),
        ));
    }
    let id = book.alloc_id("sched");
    let item = ScheduleItem {
        id,
        name: name.to_owned(),
        cadence,
        prompt: prompt.to_owned(),
        send,
        research: None,
        status: ScheduleStatus::Active,
        created_at: now,
        next_run_at: opening_run(cadence, tz_offset_minutes, now),
        tz_offset_minutes,
    };
    book.schedules.push(item.clone());
    Ok(item)
}

/// Saves a search-then-send job. Nothing is transmitted here.
///
/// One saved person is stored as `person:<id>`. A unique group name or exact
/// group id is stored as that group's id. A person job later sends one new
/// finding per fire. A group job later sends one short summary.
#[expect(
    clippy::too_many_arguments,
    reason = "same fields as create_in_book, plus the people and groups used to bind one recipient"
)]
pub fn create_research_in_book(
    book: &mut ScheduleBook,
    name: &str,
    cadence: &str,
    prompt: &str,
    request: ResearchRequest,
    people: &PeopleBook,
    groups: &[SyncedGroup],
    now: Timestamp,
    tz_offset_minutes: i32,
) -> Result<ScheduleItem, ScheduleError> {
    let ResearchRequest {
        channel,
        recipient,
        query,
    } = request;
    let name = name.trim();
    let prompt = prompt.trim();
    if name.is_empty() || prompt.is_empty() {
        return Err(ScheduleError(
            "Give the task a name and say what Sovra should do.".into(),
        ));
    }
    let query = query.trim();
    if query.is_empty() {
        return Err(ScheduleError("Say what to search for.".into()));
    }
    if channel != ChannelKind::WhatsApp {
        return Err(ScheduleError(
            "A search that sends works on WhatsApp.".into(),
        ));
    }
    let recipient = bind_research_recipient(people, groups, channel, &recipient)?;
    let cadence = parse_cadence(cadence);
    let id = book.alloc_id("sched");
    let item = ScheduleItem {
        id,
        name: name.to_owned(),
        cadence,
        prompt: prompt.to_owned(),
        send: None,
        research: Some(ResearchSend {
            channel,
            recipient,
            query: query.to_owned(),
            sent: Vec::new(),
        }),
        status: ScheduleStatus::Active,
        created_at: now,
        next_run_at: opening_run(cadence, tz_offset_minutes, now),
        tz_offset_minutes,
    };
    book.schedules.push(item.clone());
    Ok(item)
}

/// The one finding this job has not already sent.
///
/// The text is that finding alone. An empty lookup, a blank hit, or a finding
/// already sent returns nothing, so the caller does not invent a message.
pub fn one_fresh_feature(ranked: &RankedSearch, already: &[String], query: &str) -> Option<String> {
    let topic = topic_words(query);
    let seen: Vec<String> = already.iter().map(|text| feature_key(text)).collect();
    ranked.hits.iter().find_map(|hit| {
        let feature = feature_text(hit);
        let key = feature_key(&feature);
        if feature.is_empty() || seen.iter().any(|sent| same_fact(sent, &key)) {
            return None;
        }
        // "iPhone Duo features" must not send a page about Google Duo or the first iPhone.
        let page = format!("{} {} {}", hit.title, hit.snippet, hit.url).to_lowercase();
        if !topic.iter().all(|word| page.contains(word.as_str())) {
            return None;
        }
        validate_message(&feature).ok()?;
        Some(feature)
    })
}

/// Words a found page must mention to be about what was asked. Generic words such
/// as "features" or "latest" say what kind of fact is wanted, not its subject.
fn topic_words(query: &str) -> Vec<String> {
    const GENERIC: [&str; 14] = [
        "the",
        "and",
        "for",
        "about",
        "new",
        "latest",
        "news",
        "feature",
        "features",
        "update",
        "updates",
        "info",
        "information",
        "facts",
    ];
    query
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|word| word.chars().count() >= 2 && !GENERIC.contains(&word.as_str()))
        .collect()
}

/// One key cut off where the other goes on is the same fact, once it is long
/// enough to say something ("iPhone Duo features a 7.6-inch inner display …").
fn same_fact(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    short == long
        || (short.split(' ').count() >= 6
            && long.starts_with(short)
            && long[short.len()..].starts_with(' '))
}

/// The same fact with feed debris, other spacing or a cut-off ending is not new.
fn feature_key(text: &str) -> String {
    readable_line(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(12)
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Records one new finding on the job when the lookup has something new to send.
pub fn take_fresh_feature(
    book: &mut ScheduleBook,
    schedule_id: &str,
    ranked: &RankedSearch,
) -> Option<String> {
    let (already, query) = book
        .schedules
        .iter()
        .find(|item| item.id == schedule_id)
        .and_then(|item| item.research.as_ref())
        .map(|research| (research.sent.clone(), research.query.clone()))
        .unwrap_or_default();
    let feature = one_fresh_feature(ranked, &already, &query)?;
    let research = book
        .schedules
        .iter_mut()
        .find(|item| item.id == schedule_id)
        .and_then(|item| item.research.as_mut())?;
    research.sent.push(feature.clone());
    Some(feature)
}

fn feature_text(hit: &SearchHit) -> String {
    let snippet = readable_line(&hit.snippet);
    if !snippet.is_empty() {
        return snippet;
    }
    readable_line(&hit.title)
}

/// Search feeds can leak XML wrappers (`<![CDATA[`, `]]>`) into snippets; a text
/// to a person must never start with that debris.
fn readable_line(value: &str) -> String {
    plain_line(&value.replace("<![CDATA[", " ").replace("]]>", " "))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn bind_research_recipient(
    people: &PeopleBook,
    groups: &[SyncedGroup],
    channel: ChannelKind,
    recipient: &str,
) -> Result<String, ScheduleError> {
    let recipient = recipient.trim();
    if recipient.is_empty() {
        return Err(ScheduleError(
            "Say who should get what the search finds.".into(),
        ));
    }
    if let Some(id) = recipient.strip_prefix("person:") {
        people
            .messaging_address(id, channel)
            .map_err(|error| ScheduleError(error.to_string()))?;
        return Ok(format!("person:{id}"));
    }
    if concrete_scheduled_recipient(channel, recipient).is_ok() {
        return Ok(recipient.to_owned());
    }
    match people.people_for(recipient).as_slice() {
        [person] => {
            people
                .messaging_address(&person.id, channel)
                .map_err(|error| ScheduleError(error.to_string()))?;
            Ok(format!("person:{}", person.id))
        }
        [] => {
            if people.people.is_empty() && groups.is_empty() {
                return Err(ScheduleError(nobody_saved(people, recipient)));
            }
            match resolve_scheduled_group(groups, channel, recipient) {
                Ok(id) => Ok(id),
                Err(error) => {
                    let message = error.to_string();
                    if message.contains("More than one") || people.people.is_empty() {
                        Err(ScheduleError(message))
                    } else {
                        Err(ScheduleError(nobody_saved(people, recipient)))
                    }
                }
            }
        }
        many => Err(ScheduleError(which_person(recipient, many))),
    }
}

pub fn pause_in_book(book: &mut ScheduleBook, id: &str) -> Result<(), ScheduleError> {
    let item = book
        .schedules
        .iter_mut()
        .find(|item| item.id == id)
        .ok_or_else(|| ScheduleError("That repeating task is no longer here.".into()))?;
    item.status = ScheduleStatus::Paused;
    retry::cancel_waiting(book, id);
    Ok(())
}

pub fn resume_in_book(
    book: &mut ScheduleBook,
    id: &str,
    now: Timestamp,
) -> Result<(), ScheduleError> {
    let item = book
        .schedules
        .iter_mut()
        .find(|item| item.id == id)
        .ok_or_else(|| ScheduleError("That repeating task is no longer here.".into()))?;
    if item.send.as_ref().and_then(ScheduledSend::remaining) == Some(0) {
        return Err(ScheduleError(SERIES_DONE.into()));
    }
    item.status = ScheduleStatus::Active;
    item.next_run_at = next_run_after(item.cadence, item.tz_offset_minutes, now);
    Ok(())
}

pub fn delete_in_book(book: &mut ScheduleBook, id: &str) -> bool {
    let before = book.schedules.len();
    book.schedules.retain(|item| item.id != id);
    retry::cancel_waiting(book, id);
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
    if item.send.as_ref().and_then(ScheduledSend::remaining) == Some(0) {
        return Err(ScheduleError(SERIES_DONE.into()));
    }
    let dispatch = session_id.is_none();
    let session_id = session_id.unwrap_or_else(|| format!("{}-now-{}", item.id, now.0));
    let fire = due_fire(&item, session_id.clone());
    let mut pending = None;
    if let Some(stored) = book.schedules.iter_mut().find(|row| row.id == item.id) {
        if dispatch {
            rotate_send(stored);
        }
        if item.cadence.is_one_shot() {
            stored.status = ScheduleStatus::Paused;
        }
        if dispatch {
            pending = PendingDelivery::for_fire(&fire, stored, now).map(Box::new);
        }
    }
    let run_id = book.alloc_id("sched-run");
    book.push_run(ScheduleRun {
        id: run_id,
        schedule_id: item.id,
        session_id,
        started_at: now,
        finished_at: None,
        outcome: None,
        error: None,
        attempt: 1,
        retry_at: None,
        pending,
    });
    if dispatch { Ok(Some(fire)) } else { Ok(None) }
}

fn due_fire(item: &ScheduleItem, session_id: String) -> DueFire {
    DueFire {
        schedule_id: item.id.clone(),
        name: item.name.clone(),
        prompt: fire_prompt(item),
        session_id,
        send: item.send.clone(),
        research: item.research.clone(),
        attempt: 1,
        wire_id: None,
    }
}

fn fire_prompt(item: &ScheduleItem) -> String {
    format!("[Schedule: {}] {}", item.name, item.prompt)
}

/// Moves a task's words on after one went out. Texts that take turns go to the
/// back of the queue. A series drops the one just sent and stops after the last.
fn rotate_send(item: &mut ScheduleItem) {
    let Some(send) = &mut item.send else {
        return;
    };
    if send.stop_after_last {
        if send.alternatives.is_empty() {
            send.text.clear();
            item.status = ScheduleStatus::Paused;
        } else {
            send.text = send.alternatives.remove(0);
        }
    } else if !send.alternatives.is_empty() {
        std::mem::swap(&mut send.text, &mut send.alternatives[0]);
        send.alternatives.rotate_left(1);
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

/// Saves a timed `WhatsApp` or Telegram text. A name is looked up across every
/// saved person before it can be rejected. One match is stored as `person:<id>`.
#[expect(
    clippy::too_many_arguments,
    reason = "same fields as create_in_book, plus the people and groups used to bind one recipient"
)]
pub fn create_send_in_book(
    book: &mut ScheduleBook,
    people: &PeopleBook,
    groups: &[SyncedGroup],
    name: &str,
    cadence: &str,
    prompt: &str,
    send: ScheduledSend,
    now: Timestamp,
    tz_offset_minutes: i32,
) -> Result<ScheduleItem, ScheduleError> {
    let send = bind_timed_recipient(people, groups, send)?;
    create_in_book(
        book,
        name,
        cadence,
        prompt,
        Some(send),
        now,
        tz_offset_minutes,
    )
}

/// Stores a timed recipient the job can send later. A number, `me`, a chat id,
/// or `person:<id>` is kept. A name is looked up across every saved person:
/// one match is stored as that person's id, and several matches are refused
/// with their names so the person can choose.
pub fn bind_timed_recipient(
    people: &PeopleBook,
    groups: &[SyncedGroup],
    send: ScheduledSend,
) -> Result<ScheduledSend, ScheduleError> {
    let recipient = send.recipient.trim();
    if recipient.is_empty() {
        return Err(ScheduleError(
            "Say who the timed message should go to.".into(),
        ));
    }
    if concrete_scheduled_recipient(send.channel, recipient).is_ok() {
        return validated_send(send);
    }
    match people.people_for(recipient).as_slice() {
        [person] => {
            people
                .messaging_address(&person.id, send.channel)
                .map_err(|error| ScheduleError(error.to_string()))?;
            validated_send(ScheduledSend {
                recipient: format!("person:{}", person.id),
                channel: send.channel,
                text: send.text,
                alternatives: Vec::new(),
                stop_after_last: false,
            })
        }
        [] => {
            if send.channel == ChannelKind::WhatsApp {
                match resolve_scheduled_group(groups, send.channel, recipient) {
                    Ok(id) => {
                        return validated_send(ScheduledSend {
                            recipient: id,
                            channel: send.channel,
                            text: send.text,
                            alternatives: Vec::new(),
                            stop_after_last: false,
                        });
                    }
                    Err(error) if error.to_string().contains("More than one") => {
                        return Err(ScheduleError(error.to_string()));
                    }
                    Err(_) => {}
                }
            }
            Err(ScheduleError(nobody_saved(people, recipient)))
        }
        many => Err(ScheduleError(which_person(recipient, many))),
    }
}

fn nobody_saved(people: &PeopleBook, recipient: &str) -> String {
    if people.people.is_empty() {
        "Nobody is saved yet. Connect WhatsApp in Settings, wait until your contacts appear, then say the name again.".into()
    } else {
        format!(
            "I looked through all {} saved people and nobody matches \"{recipient}\".",
            people.people.len()
        )
    }
}

fn which_person(recipient: &str, people: &[&crate::people::Person]) -> String {
    let shown: Vec<_> = people.iter().take(8).map(|person| person.title()).collect();
    let extra = people.len().saturating_sub(shown.len());
    let mut message = format!(
        "More than one saved person matches \"{recipient}\". Say which one: {}.",
        shown.join(", ")
    );
    if extra > 0 {
        use std::fmt::Write;
        let _ = write!(message, " And {extra} more. Say more of the name.");
    }
    message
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
    if send.alternatives.len() >= 100 {
        return Err(ScheduleError(
            "Choose at most 100 messages to take turns sending.".into(),
        ));
    }
    for text in &send.alternatives {
        validate_message(text).map_err(|error| ScheduleError(error.to_string()))?;
    }
    Ok(ScheduledSend {
        channel: send.channel,
        recipient: recipient.to_owned(),
        text: send.text,
        alternatives: send.alternatives,
        stop_after_last: send.stop_after_last,
    })
}

/// One-shots pause after they fire so a later tick cannot run them again.
/// A bounded repeat pauses when the next slot would fall outside its window.
fn follow_on_after_run(item: &mut ScheduleItem, now: Timestamp) {
    if item.cadence.is_one_shot() {
        item.status = ScheduleStatus::Paused;
        return;
    }
    if let ScheduleCadence::EveryFor {
        every_ms,
        window_ms,
    } = item.cadence
    {
        let next = item.next_run_at.0.saturating_add(every_ms.max(1));
        let end = item.created_at.0.saturating_add(window_ms.max(0));
        item.next_run_at = Timestamp(next);
        if next >= end {
            item.status = ScheduleStatus::Paused;
        }
        return;
    }
    item.next_run_at = next_run_after(item.cadence, item.tz_offset_minutes, now);
}

/// First due time. A bounded repeat is due when it is saved. Other cadences
/// wait until the next instant strictly after `now`.
fn opening_run(cadence: ScheduleCadence, tz_offset_minutes: i32, now: Timestamp) -> Timestamp {
    if matches!(cadence, ScheduleCadence::EveryFor { .. }) {
        now
    } else {
        next_run_after(cadence, tz_offset_minutes, now)
    }
}

/// A bounded repeat sends only while both the scheduled slot and the tick are
/// still inside the window that started when the job was saved.
fn bounded_repeat_open(item: &ScheduleItem, now: Timestamp) -> bool {
    let ScheduleCadence::EveryFor { window_ms, .. } = item.cadence else {
        return true;
    };
    let end = item.created_at.0.saturating_add(window_ms.max(0));
    item.next_run_at.0 < end && now.0 < end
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
        let outcome = if succeeded {
            RunOutcome::Succeeded
        } else {
            RunOutcome::Failed
        };
        let error = error
            .map(|reason| reason.trim().to_owned())
            .filter(|reason| !reason.is_empty());
        retry::close(run, outcome, error, now);
        true
    } else {
        false
    }
}

pub fn compute_stats(book: &ScheduleBook, now: Timestamp) -> ScheduleStats {
    let total_schedules = book.schedules.len();
    let active_schedules = book
        .schedules
        .iter()
        .filter(|item| item.status == ScheduleStatus::Active)
        .count();
    let offset = book
        .schedules
        .first()
        .map_or(0, |item| item.tz_offset_minutes);
    let today = civil_clock(now, offset).days;
    let month_ago = Timestamp(now.0.saturating_sub(30 * DAY_MS));
    let runs_today = u32::try_from(
        book.runs
            .iter()
            .filter(|run| civil_clock(run.started_at, offset).days == today)
            .count(),
    )
    .unwrap_or(u32::MAX);
    let window: Vec<_> = book
        .runs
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
    }
}

pub fn timeline_marks(
    book: &ScheduleBook,
    now: Timestamp,
    range: TimelineRange,
) -> Vec<TimelineMark> {
    let span = range.duration_ms();
    let start = Timestamp(now.0.saturating_sub(span));
    let end = Timestamp(now.0.saturating_add(span));
    let mut marks = Vec::new();
    for run in &book.runs {
        if run.started_at.0 < start.0 || run.started_at.0 > end.0 {
            continue;
        }
        let Some(item) = book
            .schedules
            .iter()
            .find(|item| item.id == run.schedule_id)
        else {
            continue;
        };
        let kind = match run.outcome {
            Some(RunOutcome::Succeeded) => TimelineMarkKind::Succeeded,
            Some(RunOutcome::Failed) => TimelineMarkKind::Failed,
            Some(RunOutcome::Skipped) => TimelineMarkKind::Skipped,
            None => TimelineMarkKind::InFlight,
        };
        marks.push(TimelineMark {
            schedule_id: item.id.clone(),
            schedule_name: item.name.clone(),
            at: run.started_at,
            kind,
        });
    }
    for item in &book.schedules {
        if item.status == ScheduleStatus::Paused {
            continue;
        }
        if item.next_run_at.0 >= start.0 && item.next_run_at.0 <= end.0 {
            marks.push(TimelineMark {
                schedule_id: item.id.clone(),
                schedule_name: item.name.clone(),
                at: item.next_run_at,
                kind: TimelineMarkKind::Next,
            });
        }
    }
    marks
}

pub fn snapshot_event(book: &ScheduleBook) -> ScheduleEvent {
    ScheduleEvent::Snapshot {
        schedules: book.schedules.clone(),
        runs: book.runs.clone(),
    }
}

fn clock(hour: u8, minute: u8) -> String {
    format!("{hour}:{minute:02}")
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn once_label(delay_ms: i64) -> String {
    if delay_ms < MINUTE_MS {
        "Once, soon".to_owned()
    } else if delay_ms == MINUTE_MS {
        "Once, in 1 minute".to_owned()
    } else if delay_ms % HOUR_MS == 0 {
        let hours = delay_ms / HOUR_MS;
        if hours == 1 {
            "Once, in 1 hour".to_owned()
        } else {
            format!("Once, in {hours} hours")
        }
    } else if delay_ms % MINUTE_MS == 0 {
        let minutes = delay_ms / MINUTE_MS;
        format!("Once, in {minutes} minutes")
    } else {
        "Once, soon".to_owned()
    }
}

/// "every 10 minutes for 1 hour": one job, due at the start, stopped when the
/// window ends. Checked before delay phrases so "for 1 hour" is not a one-shot.
fn parse_every_for(s: &str) -> Option<ScheduleCadence> {
    let rest = s.strip_prefix("every ")?;
    let (step, window) = rest.split_once(" for ")?;
    let every_ms = phrase_ms(step)?;
    let window_ms = phrase_ms(window)?;
    if every_ms <= 0 || window_ms <= every_ms {
        return None;
    }
    Some(ScheduleCadence::EveryFor {
        every_ms,
        window_ms,
    })
}

fn phrase_ms(phrase: &str) -> Option<i64> {
    let mut words = phrase.split_whitespace();
    let qty = words.next()?;
    let unit = words.next()?;
    qty_unit_ms(qty, unit)
}

fn span_label(ms: i64) -> String {
    if ms == HOUR_MS {
        "1 hour".to_owned()
    } else if ms > 0 && ms % HOUR_MS == 0 {
        format!("{} hours", ms / HOUR_MS)
    } else if ms == MINUTE_MS {
        "1 minute".to_owned()
    } else if ms > 0 && ms % MINUTE_MS == 0 {
        format!("{} minutes", ms / MINUTE_MS)
    } else {
        "a while".to_owned()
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

fn parse_every_hours(s: &str) -> Option<u32> {
    if s == "hourly" {
        return Some(1);
    }
    let rest = s.strip_prefix("every ")?;
    if rest == "hour" || rest == "hourly" {
        return Some(1);
    }
    let rest = rest
        .strip_suffix(" hours")
        .or_else(|| rest.strip_suffix(" hour"))?;
    let rest = rest.trim();
    if rest.is_empty() {
        return Some(1);
    }
    if rest == "one" {
        return Some(1);
    }
    if rest == "four" {
        return Some(4);
    }
    rest.parse().ok()
}

/// "every 10 minutes", "every minute", "every half hour". Without this such
/// words fell through to the clock parser and became a daily time.
fn parse_every_minutes(s: &str) -> Option<u32> {
    let rest = s.strip_prefix("every ")?;
    if matches!(rest, "half hour" | "half an hour" | "half-hour") {
        return Some(30);
    }
    if matches!(rest, "minute" | "min") {
        return Some(1);
    }
    let rest = [" minutes", " minute", " mins", " min"]
        .iter()
        .find_map(|unit| rest.strip_suffix(unit))?
        .trim();
    match rest {
        "one" | "a" => Some(1),
        "two" => Some(2),
        "five" => Some(5),
        "ten" => Some(10),
        "fifteen" => Some(15),
        "twenty" => Some(20),
        "thirty" => Some(30),
        other => other.parse().ok(),
    }
}

fn parse_weekday(s: &str) -> Option<Weekday> {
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
    for (name, day) in NAMES {
        if s.split_whitespace()
            .any(|word| word.trim_matches('.') == *name)
        {
            return Some(*day);
        }
    }
    None
}

fn parse_clock(s: &str) -> Option<(u8, u8)> {
    if s.contains("morning") && !s.contains(':') && !has_hour_number(s) {
        return Some((9, 0));
    }
    if s.contains("afternoon") && !s.contains(':') && !has_hour_number(s) {
        return Some((15, 0));
    }
    if s.contains("evening") && !s.contains(':') && !has_hour_number(s) {
        return Some((18, 0));
    }
    if s.contains("night") && !s.contains(':') && !has_hour_number(s) {
        return Some((21, 0));
    }
    let tokens: Vec<&str> = s.split_whitespace().collect();
    for (index, token) in tokens.iter().enumerate() {
        if *token == "at"
            && let Some(next) = tokens.get(index + 1)
            && let Some(parsed) = parse_hhmm(next)
        {
            return Some(parsed);
        }
        if let Some(parsed) = parse_hhmm(token) {
            return Some(parsed);
        }
    }
    None
}

fn has_hour_number(s: &str) -> bool {
    s.split_whitespace()
        .any(|token| parse_hhmm(token).is_some())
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

struct CivilClock {
    days: i64,
    hour: u8,
    minute: u8,
}

fn civil_clock(at: Timestamp, tz_offset_minutes: i32) -> CivilClock {
    let local = at.0 + i64::from(tz_offset_minutes) * MINUTE_MS;
    let days = local.div_euclid(DAY_MS);
    let tod = local.rem_euclid(DAY_MS);
    CivilClock {
        days,
        hour: u8::try_from(tod / HOUR_MS).unwrap_or(0),
        minute: u8::try_from((tod % HOUR_MS) / MINUTE_MS).unwrap_or(0),
    }
}

fn from_civil(days: i64, hour: u8, minute: u8, tz_offset_minutes: i32) -> Timestamp {
    let local = days * DAY_MS + i64::from(hour) * HOUR_MS + i64::from(minute) * MINUTE_MS;
    Timestamp(local - i64::from(tz_offset_minutes) * MINUTE_MS)
}

fn next_civil_after(
    from: Timestamp,
    tz_offset_minutes: i32,
    hour: u8,
    minute: u8,
    weekday: Option<Weekday>,
    weekdays_only: bool,
) -> Timestamp {
    let start = civil_clock(from, tz_offset_minutes);
    for add in 0..14 {
        let days = start.days + add;
        let candidate = from_civil(days, hour, minute, tz_offset_minutes);
        if candidate.0 <= from.0 {
            continue;
        }
        let day = Weekday::from_unix_days(days);
        if weekdays_only && matches!(day, Weekday::Saturday | Weekday::Sunday) {
            continue;
        }
        if weekday.is_some_and(|wanted| wanted != day) {
            continue;
        }
        return candidate;
    }
    from_civil(start.days + 1, hour, minute, tz_offset_minutes)
}

mod retry;
pub use retry::{
    AttemptOutcome, AttemptVerdict, FailureKind, PendingDelivery, due_retries, finish_attempt,
    next_retry_at, pin_run_text, recover_runs,
};
#[cfg(test)]
use retry::{RETRY_CAP_MS, RETRY_WINDOW_MS};

#[cfg(test)]
mod retry_tests;
#[cfg(test)]
mod rotation_tests;

#[cfg(test)]
mod tests {
    use super::*;

    const NINE: i64 = 9 * HOUR_MS;

    fn feature_hit(text: &str) -> RankedSearch {
        RankedSearch {
            hits: vec![SearchHit {
                title: "iPhone Duo listing".into(),
                url: "https://example.com/duo".into(),
                snippet: text.into(),
                sources: Vec::new(),
            }],
            errors: Vec::new(),
            pages: Vec::new(),
        }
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
        let stats = compute_stats(&ScheduleBook::default(), Timestamp(0));
        assert_eq!(stats.total_schedules, 0);
        assert_eq!(stats.active_schedules, 0);
        assert_eq!(stats.runs_today, 0);
        assert_eq!(stats.success_rate_pct, 0);
    }

    #[test]
    fn parses_plain_words_cadence() {
        assert_eq!(
            parse_cadence(""),
            ScheduleCadence::Daily { hour: 9, minute: 0 }
        );
        assert_eq!(
            parse_cadence("daily"),
            ScheduleCadence::Daily { hour: 9, minute: 0 }
        );
        assert_eq!(
            parse_cadence("every morning"),
            ScheduleCadence::Daily { hour: 9, minute: 0 }
        );
        assert_eq!(
            parse_cadence("every morning at 7:30"),
            ScheduleCadence::Daily {
                hour: 7,
                minute: 30
            }
        );
        assert_eq!(
            parse_cadence("weekdays at 9"),
            ScheduleCadence::Weekdays { hour: 9, minute: 0 }
        );
        assert_eq!(
            parse_cadence("every 4 hours"),
            ScheduleCadence::EveryHours { hours: 4 }
        );
        assert_eq!(
            parse_cadence("every hour"),
            ScheduleCadence::EveryHours { hours: 1 }
        );
        assert_eq!(
            parse_cadence("fridays at 16:00"),
            ScheduleCadence::Weekly {
                weekday: Weekday::Friday,
                hour: 16,
                minute: 0
            }
        );
        assert_eq!(
            parse_cadence("fridays at 4pm"),
            ScheduleCadence::Weekly {
                weekday: Weekday::Friday,
                hour: 16,
                minute: 0
            }
        );
        assert_eq!(
            parse_cadence("every day at 12:00"),
            ScheduleCadence::Daily {
                hour: 12,
                minute: 0
            }
        );
        assert_eq!(
            parse_cadence("every day at 9pm"),
            ScheduleCadence::Daily {
                hour: 21,
                minute: 0
            }
        );
        assert_eq!(
            parse_cadence("mondays at 8"),
            ScheduleCadence::Weekly {
                weekday: Weekday::Monday,
                hour: 8,
                minute: 0
            }
        );
        assert_eq!(
            parse_cadence("Daily · 09:00 GST"),
            ScheduleCadence::Daily { hour: 9, minute: 0 }
        );
        assert_eq!(
            parse_cadence("every morning at 6:15 am"),
            ScheduleCadence::Daily {
                hour: 6,
                minute: 15
            }
        );
        assert_eq!(
            parse_cadence("every morning at 615 am"),
            ScheduleCadence::Daily {
                hour: 6,
                minute: 15
            }
        );
        assert_eq!(
            parse_cadence("in 1 minute"),
            ScheduleCadence::Once {
                delay_ms: MINUTE_MS
            }
        );
        assert_eq!(
            parse_cadence("in a minute"),
            ScheduleCadence::Once {
                delay_ms: MINUTE_MS
            }
        );
        assert_eq!(
            parse_cadence("just once"),
            ScheduleCadence::Once { delay_ms: 0 }
        );
        assert_eq!(
            parse_cadence("3:53"),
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
            let cadence = parse_cadence(phrase);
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
                next_run_after(cadence, 0, now),
                Timestamp(now.0 + MINUTE_MS)
            );
            let label = cadence.label();
            assert!(!label.contains("Every day"), "{phrase} labeled {label}");
            assert_eq!(label, "Once, in 1 minute");
        }
        let once = parse_cadence("just once");
        assert_eq!(once, ScheduleCadence::Once { delay_ms: 0 });
        let once_next = next_run_after(once, 0, now);
        assert_eq!(once_next, now);
        assert!(once_next.0 - now.0 < MINUTE_MS);
        assert_eq!(once.label(), "Once, soon");
        assert!(!once.label().contains("Every day"));
    }

    #[test]
    fn dad_hour_sends_six_looked_up_features_then_stops() {
        use crate::people::Reach;

        const FEATURES: [&str; 6] = [
            "A large inner display folds open.",
            "A cover screen works while the phone is closed.",
            "Apple Intelligence runs on the device.",
            "Cameras sit on both sides.",
            "The battery lasts all day.",
            "The apps you already use still run.",
        ];
        const QUERY: &str = "iPhone Duo features";
        let cadence = "every 10 minutes for 1 hour";
        let parsed = parse_cadence(cadence);
        assert_eq!(
            parsed,
            ScheduleCadence::EveryFor {
                every_ms: 10 * MINUTE_MS,
                window_ms: HOUR_MS,
            }
        );
        assert_eq!(parsed.label(), "Every 10 minutes for 1 hour");

        let request = |recipient: &str| ResearchRequest {
            channel: ChannelKind::WhatsApp,
            recipient: recipient.into(),
            query: QUERY.into(),
        };
        let mut empty = ScheduleBook::default();
        let missing = create_research_in_book(
            &mut empty,
            "Text Dad",
            cadence,
            "Look up one new iPhone Duo feature and text Dad",
            request("dad"),
            &PeopleBook::default(),
            &[],
            Timestamp(0),
            0,
        )
        .expect_err("empty book");
        assert!(missing.to_string().contains("Nobody is saved"), "{missing}");
        assert!(!missing.to_string().contains("person:"), "{missing}");
        assert_eq!(empty.schedules.len(), 0);

        let mut unnumbered_people = PeopleBook::default();
        unnumbered_people.observe_handle(Reach::Email, "dad@example.com", "Dad");
        unnumbered_people.observe_handle(Reach::WhatsApp, "+447700900222", "Aiden Hall");
        let mut unnumbered = ScheduleBook::default();
        let no_number = create_research_in_book(
            &mut unnumbered,
            "Text Dad",
            cadence,
            "Look up one new iPhone Duo feature and text Dad",
            request("dad"),
            &unnumbered_people,
            &[],
            Timestamp(0),
            0,
        )
        .expect_err("dad has no whatsapp number");
        let no_number = no_number.to_string();
        assert!(no_number.contains("not on WhatsApp"), "{no_number}");
        assert!(!no_number.contains("+447700900222"), "{no_number}");
        assert_eq!(unnumbered.schedules.len(), 0);

        let mut people = PeopleBook::default();
        people.observe_handle(Reach::WhatsApp, "+447700900111", "Dad");
        people.observe_handle(Reach::WhatsApp, "+447700900222", "Aiden Hall");
        for words in ["dad", "my dad"] {
            let found = people.people_for(words);
            assert_eq!(found.len(), 1, "{words}");
            assert_eq!(found[0].id, "person-1");
            assert_eq!(found[0].title(), "Dad");
        }

        let mut book = ScheduleBook::default();
        let item = create_research_in_book(
            &mut book,
            "Text Dad",
            cadence,
            "Look up one new iPhone Duo feature and text Dad",
            request("my dad"),
            &people,
            &[],
            Timestamp(0),
            0,
        )
        .expect("one saved dad");
        assert_eq!(book.schedules.len(), 1);
        assert_eq!(item.next_run_at, Timestamp(0));
        assert!(
            item.send.is_none(),
            "the message is not frozen at create time"
        );
        let saved = item.research.expect("lookup job");
        assert_eq!(saved.recipient, "person:person-1");
        assert_eq!(saved.channel, ChannelKind::WhatsApp);
        assert_eq!(saved.query, QUERY);
        assert_eq!(saved.sent.len(), 0);

        let mut sent = Vec::new();
        let mut sent_at = Vec::new();
        for (step, feature) in FEATURES.iter().enumerate() {
            let at = Timestamp(i64::try_from(step).expect("slot") * 10 * MINUTE_MS);
            assert_eq!(book.schedules[0].next_run_at, at, "due slot {step}");
            let effect = tick(&mut book, at);
            assert_eq!(effect.fire.len(), 1, "slot {step}");
            let fire = &effect.fire[0];
            assert!(fire.send.is_none(), "slot {step} has no frozen text");
            let research = fire.research.clone().expect("lookup");
            assert_eq!(research.recipient, saved.recipient);
            assert_eq!(research.channel, ChannelKind::WhatsApp);
            assert_eq!(research.sent.len(), step);
            let text = take_fresh_feature(&mut book, &fire.schedule_id, &feature_hit(feature))
                .expect("one new feature");
            assert_eq!(text, *feature);
            assert_ne!(text, QUERY);
            assert_ne!(text, fire.prompt);
            sent.push(text);
            sent_at.push(at.0);
            assert!(complete_run(&mut book, &fire.session_id, true, None, at));
        }
        assert_eq!(sent, FEATURES);
        assert_eq!(
            sent_at,
            vec![
                0,
                10 * MINUTE_MS,
                20 * MINUTE_MS,
                30 * MINUTE_MS,
                40 * MINUTE_MS,
                50 * MINUTE_MS,
            ]
        );
        let remembered = book.schedules[0]
            .research
            .as_ref()
            .expect("lookup job")
            .sent
            .clone();
        assert_eq!(remembered, FEATURES);
        let repeated = take_fresh_feature(&mut book, &item.id, &feature_hit(FEATURES[0]));
        assert!(
            repeated.is_none(),
            "a feature already sent is not sent again"
        );
        assert_eq!(
            book.schedules[0].research.as_ref().expect("lookup").sent,
            remembered
        );
        let blank = take_fresh_feature(
            &mut book,
            &item.id,
            &RankedSearch {
                hits: vec![SearchHit {
                    title: " ".into(),
                    url: "https://example.com/blank".into(),
                    snippet: " ".into(),
                    sources: Vec::new(),
                }],
                errors: Vec::new(),
                pages: Vec::new(),
            },
        );
        assert!(blank.is_none(), "a blank lookup does not invent a feature");
        let empty = take_fresh_feature(
            &mut book,
            &item.id,
            &RankedSearch {
                hits: Vec::new(),
                errors: vec!["offline".into()],
                pages: Vec::new(),
            },
        );
        assert!(empty.is_none(), "an empty lookup sends nothing");
        let after = tick(&mut book, Timestamp(HOUR_MS));
        assert_eq!(after.fire.len(), 0);
        assert_eq!(after.skipped.len(), 0);
        assert_eq!(book.schedules[0].status, ScheduleStatus::Paused);
        assert_eq!(book.schedules.len(), 1);

        // A card saved as exactly "Dad" is not ambiguous beside "Dad Smith"; two
        // cards that only contain the word still are.
        let mut two = PeopleBook::default();
        two.observe_handle(Reach::WhatsApp, "+447700900111", "Dad Barney");
        two.observe_handle(Reach::WhatsApp, "+447700900333", "Dad Smith");
        let mut ambiguous = ScheduleBook::default();
        let err = create_research_in_book(
            &mut ambiguous,
            "Text Dad",
            cadence,
            "Look up one new iPhone Duo feature and text Dad",
            request("dad"),
            &two,
            &[],
            Timestamp(0),
            0,
        )
        .expect_err("two dads");
        let err = err.to_string();
        assert!(err.contains("Dad") && err.contains("Dad Smith"), "{err}");
        assert!(err.contains("which"), "{err}");
        assert!(!err.contains("+447"), "{err}");
        assert_eq!(ambiguous.schedules.len(), 0);
    }

    #[test]
    fn a_feature_must_be_about_the_asked_subject_and_not_a_repeat() {
        let hit = |title: &str, snippet: &str| SearchHit {
            title: title.into(),
            url: "https://example.com/page".into(),
            snippet: snippet.into(),
            sources: Vec::new(),
        };
        let ranked = RankedSearch {
            hits: vec![
                hit(
                    "Google Duo",
                    "Google Announces Four New Duo Features for calls",
                ),
                hit("iPhone", "The first iPhone features a Samsung S5L8900 chip"),
                hit(
                    "iPhone Duo review",
                    "iPhone Duo features a 7.6-inch inner display …",
                ),
                hit("iPhone Duo on CNET", "The iPhone Duo passed 281,000 folds."),
            ],
            errors: Vec::new(),
            pages: Vec::new(),
        };
        let query = "iPhone Duo features";
        assert_eq!(
            one_fresh_feature(&ranked, &[], query).as_deref(),
            Some("iPhone Duo features a 7.6-inch inner display …")
        );
        // The same fact sent earlier with feed debris and a different cut-off is not new.
        let already =
            vec!["]]>iPhone Duo features a 7.6-inch inner display that provides".to_owned()];
        assert_eq!(
            one_fresh_feature(&ranked, &already, query).as_deref(),
            Some("The iPhone Duo passed 281,000 folds.")
        );
        assert_eq!(
            topic_words("investments in AI in the UAE"),
            ["investments", "in", "ai", "in", "uae"]
        );
    }

    #[test]
    fn a_found_feature_never_carries_feed_debris_to_the_person() {
        let hit = SearchHit {
            title: "iPhone Duo".into(),
            url: "https://example.com/duo".into(),
            snippet: "]]>iPhone Duo features a 7.6-inch   inner display <![CDATA[".into(),
            sources: Vec::new(),
        };
        assert_eq!(
            feature_text(&hit),
            "iPhone Duo features a 7.6-inch inner display"
        );
    }

    #[test]
    fn a_timed_text_to_dad_stores_the_one_saved_person_who_matches() {
        use crate::people::Reach;

        let mut people = PeopleBook::default();
        let missing = bind_timed_recipient(
            &people,
            &[],
            ScheduledSend {
                channel: ChannelKind::WhatsApp,
                recipient: "dad".into(),
                text: "On my way".into(),
                alternatives: Vec::new(),
                stop_after_last: false,
            },
        )
        .unwrap_err();
        assert!(missing.to_string().contains("Nobody is saved"), "{missing}");
        people.observe_handle(Reach::WhatsApp, "+447700900111", "Dad");
        people.observe_handle(Reach::WhatsApp, "+447700900222", "Aiden Hall");
        let send = bind_timed_recipient(
            &people,
            &[],
            ScheduledSend {
                channel: ChannelKind::WhatsApp,
                recipient: "my dad".into(),
                text: "On my way".into(),
                alternatives: Vec::new(),
                stop_after_last: false,
            },
        )
        .expect("one dad");
        assert_eq!(send.recipient, "person:person-1");
        people.observe_handle(Reach::WhatsApp, "+447700900333", "Dad Smith");
        let exact = bind_timed_recipient(
            &people,
            &[],
            ScheduledSend {
                channel: ChannelKind::WhatsApp,
                recipient: "Dad".into(),
                text: "On my way".into(),
                alternatives: Vec::new(),
                stop_after_last: false,
            },
        )
        .expect("the card saved as exactly Dad wins over Dad Smith");
        assert_eq!(exact.recipient, "person:person-1");
        let mut two = PeopleBook::default();
        two.observe_handle(Reach::WhatsApp, "+447700900111", "Dad Barney");
        two.observe_handle(Reach::WhatsApp, "+447700900333", "Dad Smith");
        let ambiguous = bind_timed_recipient(
            &two,
            &[],
            ScheduledSend {
                channel: ChannelKind::WhatsApp,
                recipient: "dad".into(),
                text: "On my way".into(),
                alternatives: Vec::new(),
                stop_after_last: false,
            },
        )
        .unwrap_err();
        let text = ambiguous.to_string();
        assert!(text.contains("Dad") && text.contains("Dad Smith"), "{text}");
        assert!(text.contains("which"), "{text}");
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
            0,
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

        let too_soon = tick(&mut book, Timestamp(MINUTE_MS - 1));
        assert_eq!(too_soon.fire, Vec::new());

        let due = tick(&mut book, Timestamp(MINUTE_MS));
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

        let later = tick(&mut book, Timestamp(MINUTE_MS * 10));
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
            alternatives: Vec::new(),
            stop_after_last: false,
        };
        let item = create_in_book(
            &mut book,
            "Wake Ryan",
            "in 1 minute",
            "Send Ryan a WhatsApp: wake up from sovra",
            Some(send.clone()),
            Timestamp(0),
            0,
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

        let due = tick(&mut book, Timestamp(MINUTE_MS));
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
                    alternatives: Vec::new(),
                    stop_after_last: false,
                }),
                Timestamp(0),
                0,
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
                alternatives: Vec::new(),
                stop_after_last: false,
            }),
            Timestamp(0),
            0,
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
                alternatives: Vec::new(),
                stop_after_last: false,
            }),
            Timestamp(0),
            0,
        )
        .expect("phone is concrete");
        let due_failed = tick(&mut failed_book, Timestamp(MINUTE_MS));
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
            0,
        )
        .expect("create soon");
        assert_eq!(soon.cadence_label(), "Once, soon");
        let first = tick(&mut soon_book, Timestamp(5_000));
        assert_eq!(first.fire.len(), 1);
        assert!(complete_run(
            &mut soon_book,
            &first.fire[0].session_id,
            true,
            None,
            Timestamp(5_001)
        ));
        let again = tick(&mut soon_book, Timestamp(5_000 + DAY_MS));
        assert_eq!(again.fire, Vec::new());
    }

    #[test]
    fn morning_615_is_0615_in_dubai_not_nine_or_utc() {
        const DUBAI: i32 = 240;
        for phrase in ["every morning at 6:15 am", "every morning at 615 am"] {
            let cadence = parse_cadence(phrase);
            assert_eq!(
                cadence,
                ScheduleCadence::Daily {
                    hour: 6,
                    minute: 15
                },
                "{phrase}"
            );
            let midnight = from_civil(20_000, 0, 0, DUBAI);
            let next = next_run_after(cadence, DUBAI, midnight);
            assert_eq!(next, from_civil(20_000, 6, 15, DUBAI), "{phrase}");
            let utc = civil_clock(next, 0);
            assert_eq!((utc.hour, utc.minute), (2, 15), "{phrase}");
            let dubai = civil_clock(next, DUBAI);
            assert_eq!((dubai.hour, dubai.minute), (6, 15), "{phrase}");
        }
    }

    #[test]
    fn next_run_advances_from_the_supplied_timestamp() {
        let daily = ScheduleCadence::Daily { hour: 9, minute: 0 };
        assert_eq!(next_run_after(daily, 0, Timestamp(0)), Timestamp(NINE));
        assert_eq!(
            next_run_after(daily, 0, Timestamp(NINE)),
            Timestamp(NINE + DAY_MS)
        );
        let weekdays = ScheduleCadence::Weekdays { hour: 9, minute: 0 };
        // Friday 15:00 UTC 1970-01-02 → Monday 09:00.
        let friday_afternoon = Timestamp(DAY_MS + 15 * HOUR_MS);
        assert_eq!(
            next_run_after(weekdays, 0, friday_afternoon),
            Timestamp(4 * DAY_MS + NINE)
        );
        let fridays = ScheduleCadence::Weekly {
            weekday: Weekday::Friday,
            hour: 16,
            minute: 0,
        };
        assert_eq!(
            next_run_after(fridays, 0, Timestamp(0)),
            Timestamp(DAY_MS + 16 * HOUR_MS)
        );
        assert_eq!(
            next_run_after(ScheduleCadence::EveryHours { hours: 4 }, 0, Timestamp(0)),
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
        });
        let effect = tick(&mut book, Timestamp(NINE));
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
        });
        let first = tick(&mut book, Timestamp(NINE));
        assert_eq!(first.fire.len(), 1);
        assert_eq!(first.fire[0].prompt, "[Schedule: Brief] Say hello");
        assert!(book.in_flight("sched-1"));
        book.schedules[0].next_run_at = Timestamp(NINE);
        let second = tick(&mut book, Timestamp(NINE));
        assert_eq!(second.fire, Vec::new());
        assert_eq!(second.skipped, ["sched-1"]);
        let now = Timestamp(NINE + DAY_MS);
        assert!(recover_runs(&mut book, now));
        assert!(!book.in_flight("sched-1"));
        let next = book.schedules[0].next_run_at;
        let third = tick(&mut book, next);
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
                attempt: 0,
                retry_at: None,
                pending: None,
            },
            ScheduleRun {
                id: "r2".into(),
                schedule_id: "sched-1".into(),
                session_id: "s2".into(),
                started_at: Timestamp(NINE + HOUR_MS),
                finished_at: Some(Timestamp(NINE + HOUR_MS + 1)),
                outcome: Some(RunOutcome::Succeeded),
                error: None,
                attempt: 0,
                retry_at: None,
                pending: None,
            },
            ScheduleRun {
                id: "r3".into(),
                schedule_id: "sched-1".into(),
                session_id: "s3".into(),
                started_at: Timestamp(NINE + 2 * HOUR_MS),
                finished_at: Some(Timestamp(NINE + 2 * HOUR_MS + 1)),
                outcome: Some(RunOutcome::Failed),
                error: None,
                attempt: 0,
                retry_at: None,
                pending: None,
            },
        ];
        let stats = compute_stats(&book, Timestamp(NINE + 3 * HOUR_MS));
        assert_eq!(stats.total_schedules, 1);
        assert_eq!(stats.active_schedules, 1);
        assert_eq!(stats.runs_today, 3);
        assert_eq!(stats.success_rate_pct, 66);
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
            &PeopleBook::default(),
            std::slice::from_ref(&group),
            Timestamp(0),
            240,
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
            &PeopleBook::default(),
            std::slice::from_ref(&group),
            Timestamp(0),
            240,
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
            &PeopleBook::default(),
            &[group.clone(), twin],
            Timestamp(0),
            240,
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
            &PeopleBook::default(),
            std::slice::from_ref(&group),
            Timestamp(0),
            240,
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
            &PeopleBook::default(),
            std::slice::from_ref(&group),
            Timestamp(0),
            240,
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
            &PeopleBook::default(),
            std::slice::from_ref(&group),
            Timestamp(0),
            240,
        )
        .expect_err("empty query");
        assert!(err.0.contains("Say what to search for"), "{err}");

        let ranked = RankedSearch {
            hits: vec![SearchHit {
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
            cadence: parse_cadence("every morning at 7:30"),
            prompt: "Say hello".into(),
            send: None,
            research: None,
            status: ScheduleStatus::Active,
            created_at: Timestamp(0),
            next_run_at: Timestamp(7 * HOUR_MS + 30 * MINUTE_MS + DAY_MS),
            tz_offset_minutes: 0,
        };
        assert_eq!(item.cadence_label(), "Every day at 7:30");
        assert_eq!(item.next_run_label(Timestamp(0)), "Tomorrow at 7:30");
        assert_eq!(item.last_result_label(&[], Timestamp(0)), "Never run");
        assert!(!item.cadence_label().contains("GST"));
    }
}
