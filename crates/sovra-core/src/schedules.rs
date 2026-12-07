//! Local automations: one-shot delays, repeating cadence, next-run, and ticks.
//!
//! Pure and clock-free. Callers supply [`Timestamp`] and a timezone offset in
//! minutes east of UTC. The runtime owns sleeping, persistence, and dispatch.

use serde::{Deserialize, Serialize};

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
        }
    }

    fn is_one_shot(self) -> bool {
        matches!(self, Self::Once { .. })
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
    pub next_run_at: Timestamp,
    pub tz_offset_minutes: i32,
    /// A one-off set for a time on the clock ("tomorrow at 9"), not after an
    /// amount of time ("in 3 hours"). It follows a clock change, as a daily task
    /// does, so daylight saving cannot move it an hour. Absent on older books.
    #[serde(default)]
    pub wall_clock: bool,
}

impl ScheduleItem {
    pub fn cadence_label(&self) -> String {
        self.cadence.label()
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
        let Some(run) = runs.iter().rev().find(|run| run.schedule_id == self.id) else {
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

    /// Moves every task to the computer's current UTC offset (daylight saving
    /// or travel). Clock-time tasks keep their wall-clock time: 9:00 stays 9:00.
    /// Returns whether anything changed.
    pub fn adopt_timezone(&mut self, tz_offset_minutes: i32) -> bool {
        let mut changed = false;
        for item in &mut self.schedules {
            if item.tz_offset_minutes == tz_offset_minutes {
                continue;
            }
            let shift = i64::from(item.tz_offset_minutes) - i64::from(tz_offset_minutes);
            match item.cadence {
                ScheduleCadence::Daily { .. }
                | ScheduleCadence::Weekdays { .. }
                | ScheduleCadence::Weekly { .. } => {
                    item.next_run_at =
                        Timestamp(item.next_run_at.0.saturating_add(shift * MINUTE_MS));
                }
                ScheduleCadence::Once { .. } if item.wall_clock => {
                    item.next_run_at =
                        Timestamp(item.next_run_at.0.saturating_add(shift * MINUTE_MS));
                }
                // Elapsed-time tasks run at the same instant whatever the clock says.
                ScheduleCadence::EveryHours { .. } | ScheduleCadence::Once { .. } => {}
            }
            item.tz_offset_minutes = tz_offset_minutes;
            changed = true;
        }
        changed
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
        /// The UTC offset new tasks are saved with: the computer's own, as the
        /// runtime reads it. The page checks a one-off against it, never a guess.
        tz_offset_minutes: i32,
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
/// never a repeat. `now` and the offset place the dated ones on the clock.
///
/// Wording Sovra cannot honour (`"every 30 minutes"`, `"monthly"`, `"weekly"`
/// with no day) is refused in plain words rather than guessed as every day at
/// 9:00, because a wrong guess silently runs the task at the wrong time.
pub fn parse_cadence(
    input: &str,
    now: Timestamp,
    tz_offset_minutes: i32,
) -> Result<ScheduleCadence, ScheduleError> {
    parse_timing(input, now, tz_offset_minutes).map(|timing| timing.cadence)
}

/// A parsed cadence, and whether it is a one-off at a time on the clock.
struct Timing {
    cadence: ScheduleCadence,
    wall_clock: bool,
}

impl From<ScheduleCadence> for Timing {
    fn from(cadence: ScheduleCadence) -> Self {
        Self {
            cadence,
            wall_clock: false,
        }
    }
}

fn parse_timing(
    input: &str,
    now: Timestamp,
    tz_offset_minutes: i32,
) -> Result<Timing, ScheduleError> {
    let raw = input.trim();
    if raw.is_empty() {
        return Ok(ScheduleCadence::Daily { hour: 9, minute: 0 }.into());
    }
    let words = cadence_words(raw);
    let compact = words.join(" ");
    if compact.is_empty() {
        return Ok(ScheduleCadence::Daily { hour: 9, minute: 0 }.into());
    }

    if let Some(once) = parse_once_cadence(&compact) {
        return Ok(once.into());
    }
    if let Some(reason) = unsupported_days(&words) {
        return Err(ScheduleError(reason.to_owned()));
    }
    if let Some(once) = parse_dated_once(&words, now, tz_offset_minutes)? {
        return Ok(Timing {
            cadence: once,
            wall_clock: true,
        });
    }
    if let Some(hours) = parse_every_hours(&words) {
        return Ok(ScheduleCadence::EveryHours {
            hours: hours.clamp(1, 168),
        }
        .into());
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
        }
        .into());
    }
    if weekdays {
        return Ok(ScheduleCadence::Weekdays { hour, minute }.into());
    }
    Ok(ScheduleCadence::Daily { hour, minute }.into())
}

const NOT_UNDERSTOOD: &str = "Sovra didn't understand when to run that. Try \"every day at 9\", \
     \"weekdays at 8:30\", \"Fridays at 4pm\", \"every 4 hours\", \"tomorrow at 9\" or \"in 10 minutes\".";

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
        ScheduleCadence::EveryHours { hours } => {
            let step = i64::from(hours.max(1)) * HOUR_MS;
            Timestamp(from.0.saturating_add(step))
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
            });
            if let Some(item) = book.schedules.iter_mut().find(|item| item.id == id) {
                follow_on_after_run(item, now);
            }
            effect.too_late.push(id);
            continue;
        }
        let session_id = format!("{}-at-{}", item.id, now.0);
        let fire = due_fire(&item, session_id.clone());
        let run_id = book.alloc_id("sched-run");
        if let Some(item) = book.schedules.iter_mut().find(|item| item.id == id) {
            follow_on_after_run(item, now);
        }
        book.push_run(ScheduleRun {
            id: run_id,
            schedule_id: item.id,
            session_id,
            started_at: now,
            finished_at: None,
            outcome: None,
            error: None,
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
    let Timing {
        cadence,
        wall_clock,
    } = parse_timing(cadence, now, tz_offset_minutes)?;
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
        next_run_at: next_run_after(cadence, tz_offset_minutes, now),
        tz_offset_minutes,
        wall_clock,
    };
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
    let recipient = crate::communications::resolve_scheduled_group(groups, channel, &recipient)
        .map_err(|error| ScheduleError(error.to_string()))?;
    let Timing {
        cadence,
        wall_clock,
    } = parse_timing(cadence, now, tz_offset_minutes)?;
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
        }),
        status: ScheduleStatus::Active,
        created_at: now,
        next_run_at: next_run_after(cadence, tz_offset_minutes, now),
        tz_offset_minutes,
        wall_clock,
    };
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
) -> Result<(), ScheduleError> {
    let item = book
        .schedules
        .iter_mut()
        .find(|item| item.id == id)
        .ok_or_else(|| ScheduleError("That repeating task is no longer here.".into()))?;
    item.status = ScheduleStatus::Active;
    item.next_run_at = next_run_after(item.cadence, item.tz_offset_minutes, now);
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
    });
    if item.cadence.is_one_shot()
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
fn follow_on_after_run(item: &mut ScheduleItem, now: Timestamp) {
    if item.cadence.is_one_shot() {
        item.status = ScheduleStatus::Paused;
        return;
    }
    item.next_run_at = next_run_after(item.cadence, item.tz_offset_minutes, now);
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
    // One lookup table instead of a scan of every task per run: the page
    // redraws this on each render.
    let by_id: std::collections::HashMap<&str, &ScheduleItem> = book
        .schedules
        .iter()
        .map(|item| (item.id.as_str(), item))
        .collect();
    let mut marks = Vec::with_capacity(book.runs.len() + book.schedules.len());
    for run in &book.runs {
        if run.started_at.0 < start.0 || run.started_at.0 > end.0 {
            continue;
        }
        let Some(item) = by_id.get(run.schedule_id.as_str()) else {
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

pub fn snapshot_event(book: &ScheduleBook, tz_offset_minutes: i32) -> ScheduleEvent {
    ScheduleEvent::Snapshot {
        schedules: book.schedules.clone(),
        runs: book.runs.clone(),
        tz_offset_minutes,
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

/// "today at 5pm", "tonight", "tomorrow morning", "next Friday at 4pm": one
/// fire at that civil time. A time that has already passed is refused rather
/// than silently moved to another day.
fn parse_dated_once(
    words: &[String],
    now: Timestamp,
    tz_offset_minutes: i32,
) -> Result<Option<ScheduleCadence>, ScheduleError> {
    let has = |wanted: &str| words.iter().any(|word| word == wanted);
    if has("every") || has("each") {
        return Ok(None);
    }
    let today = civil_clock(now, tz_offset_minutes).days;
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
            return Ok(Some(once_at(
                from_civil(day, 9, 0, tz_offset_minutes),
                now,
            )?));
        };
        // "Tonight at 12" and "today at midnight" are the coming midnight, at
        // the end of the day named; the night's small hours belong to it too.
        let after_midnight =
            hour < 6 && (has("tonight") || has("night") || (has("today") && has("midnight")));
        let day = if after_midnight { day + 1 } else { day };
        from_civil(day, hour, minute, tz_offset_minutes)
    } else if has("next") || has("this") || has("coming") {
        let Some(weekday) = parse_weekday(words) else {
            return Ok(None);
        };
        let (hour, minute) = parse_clock(words).unwrap_or((9, 0));
        next_civil_after(now, tz_offset_minutes, hour, minute, Some(weekday), false)
    } else {
        return Ok(None);
    };
    Ok(Some(once_at(at, now)?))
}

fn once_at(at: Timestamp, now: Timestamp) -> Result<ScheduleCadence, ScheduleError> {
    if at.0 <= now.0 {
        return Err(ScheduleError(
            "That time has already passed. Pick a later time, or say \"tomorrow at …\".".into(),
        ));
    }
    Ok(ScheduleCadence::Once {
        delay_ms: at.0 - now.0,
    })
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

/// "5 Jan" for a day count since 1970-01-01 (proleptic Gregorian).
fn civil_date(days: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    // Howard Hinnant's days-to-civil algorithm, shifted so years start in March.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let name = usize::try_from(month - 1)
        .ok()
        .and_then(|index| MONTHS.get(index))
        .copied()
        .unwrap_or("Jan");
    format!("{day} {name}")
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

#[cfg(test)]
mod tests {
    use super::*;

    const NINE: i64 = 9 * HOUR_MS;

    /// Wording whose meaning does not depend on today's date.
    fn parse(words: &str) -> ScheduleCadence {
        parse_cadence(words, Timestamp(0), 0).expect("understood cadence")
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
                next_run_after(cadence, 0, now),
                Timestamp(now.0 + MINUTE_MS)
            );
            let label = cadence.label();
            assert!(!label.contains("Every day"), "{phrase} labeled {label}");
            assert_eq!(label, "Once, in 1 minute");
        }
        let once = parse("just once");
        assert_eq!(once, ScheduleCadence::Once { delay_ms: 0 });
        let once_next = next_run_after(once, 0, now);
        assert_eq!(once_next, now);
        assert!(once_next.0 - now.0 < MINUTE_MS);
        assert_eq!(once.label(), "Once, soon");
        assert!(!once.label().contains("Every day"));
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
            let cadence = parse(phrase);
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
            wall_clock: false,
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
            wall_clock: false,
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
        assert!(fail_stale_runs(&mut book, now));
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
            wall_clock: false,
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
            },
            ScheduleRun {
                id: "r2".into(),
                schedule_id: "sched-1".into(),
                session_id: "s2".into(),
                started_at: Timestamp(NINE + HOUR_MS),
                finished_at: Some(Timestamp(NINE + HOUR_MS + 1)),
                outcome: Some(RunOutcome::Succeeded),
                error: None,
            },
            ScheduleRun {
                id: "r3".into(),
                schedule_id: "sched-1".into(),
                session_id: "s3".into(),
                started_at: Timestamp(NINE + 2 * HOUR_MS),
                finished_at: Some(Timestamp(NINE + 2 * HOUR_MS + 1)),
                outcome: Some(RunOutcome::Failed),
                error: None,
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
            std::slice::from_ref(&group),
            Timestamp(0),
            240,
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
            wall_clock: false,
        };
        assert_eq!(item.cadence_label(), "Every day at 7:30");
        assert_eq!(item.next_run_label(Timestamp(0)), "Tomorrow at 7:30");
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
            let refused = parse_cadence(phrase, Timestamp(0), 0);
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
            0,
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
        let tz = 240;
        let now = from_civil(friday, 10, 0, tz);
        let once_at = |phrase: &str| match parse_cadence(phrase, now, tz) {
            Ok(ScheduleCadence::Once { delay_ms }) => Timestamp(now.0 + delay_ms),
            other => panic!("{phrase} became {other:?}"),
        };
        assert_eq!(once_at("tomorrow at 9"), from_civil(friday + 1, 9, 0, tz));
        assert_eq!(once_at("tomorrow"), from_civil(friday + 1, 9, 0, tz));
        assert_eq!(
            once_at("tomorrow evening at 7"),
            from_civil(friday + 1, 19, 0, tz)
        );
        assert_eq!(once_at("today at 5 pm"), from_civil(friday, 17, 0, tz));
        assert_eq!(once_at("tonight"), from_civil(friday, 21, 0, tz));
        assert_eq!(once_at("this evening at 7"), from_civil(friday, 19, 0, tz));
        assert_eq!(once_at("this afternoon"), from_civil(friday, 15, 0, tz));
        assert_eq!(
            once_at("next Monday at 8"),
            from_civil(friday + 3, 8, 0, tz)
        );
        assert_eq!(once_at("this friday at 4pm"), from_civil(friday, 16, 0, tz));
        assert!(
            parse_cadence("today at 9", now, tz).is_err(),
            "already passed"
        );
        assert!(parse_cadence("today", now, tz).is_err(), "needs a time");
        assert_eq!(
            parse_cadence("every friday at 4pm", now, tz),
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
            tz,
        )
        .expect("create");
        assert_eq!(item.next_run_at, from_civil(friday + 1, 9, 0, tz));
        assert_eq!(item.cadence_label(), "Once, in 23 hours");
        assert_eq!(item.next_run_label(now), "Tomorrow at 9:00");
        let uneven = create_in_book(
            &mut book,
            "Lunch",
            "tomorrow at 12:15",
            "Lunch",
            None,
            now,
            tz,
        )
        .expect("create");
        assert_eq!(
            uneven.cadence_label(),
            "Once",
            "the next-run time says when"
        );
        let fired = tick(&mut book, item.next_run_at);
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
            0,
        )
        .expect("create");
        let first = tick(&mut book, item.next_run_at);
        assert_eq!(first.fire.len(), 1);
        let stuck = first.fire[0].session_id.clone();

        let second = tick(&mut book, Timestamp(item.next_run_at.0 + HOUR_MS));
        assert_eq!(second.skipped, vec![item.id.clone()], "still running");
        assert_eq!(second.timed_out, Vec::<String>::new());

        let third = tick(&mut book, Timestamp(item.next_run_at.0 + MAX_RUN_MS));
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
        assert!(!tick(&mut book, Timestamp(item.next_run_at.0 + MAX_RUN_MS)).changed());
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
            60,
        )
        .expect("daily");
        let hourly = create_in_book(&mut book, "Ping", "every 4 hours", "Ping", None, now, 60)
            .expect("hourly");
        assert!(book.adopt_timezone(0));
        assert!(!book.adopt_timezone(0), "already on this offset");
        let moved = &book.schedules[0];
        assert_eq!(moved.tz_offset_minutes, 0);
        assert_eq!(moved.next_run_at, Timestamp(daily.next_run_at.0 + HOUR_MS));
        let wall = civil_clock(moved.next_run_at, 0);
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
            0,
        )
        .expect("create");
        assert_eq!(item.cadence_label(), "Once, in 30 days");
        assert_eq!(item.next_run_label(Timestamp(0)), "31 Jan at 0:00");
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
        assert!(parse_cadence("twice a day", Timestamp(0), 0).is_err());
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
            0,
        )
        .expect("create");
        assert_eq!(tick(&mut book, item.next_run_at).fire.len(), 1);
        let later = tick(&mut book, Timestamp(item.next_run_at.0 + 3 * HOUR_MS));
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
            0,
        )
        .expect("create");
        let effect = tick(&mut book, Timestamp(2 * 3_600_000));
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

    /// The rules cron settled on for a clock change: a task inside the hour
    /// that never happens runs soon after the change, and one inside the hour
    /// that happens twice runs once.
    #[test]
    fn a_skipped_hour_runs_soon_after_and_a_repeated_hour_runs_once() {
        const HOUR: i64 = 3_600_000;
        let run = |book: &mut ScheduleBook, at: i64| {
            let effect = tick(book, Timestamp(at));
            for fire in &effect.fire {
                complete_run(book, &fire.session_id, true, None, Timestamp(at));
            }
            effect.fire.len()
        };

        // Spring forward: at 02:00 the clock jumps to 03:00, so 02:30 never comes.
        let mut book = ScheduleBook::default();
        create_in_book(
            &mut book,
            "Spring",
            "every day at 2:30",
            "Hi",
            None,
            Timestamp(0),
            0,
        )
        .expect("create");
        assert_eq!(run(&mut book, 2 * HOUR - 1), 0, "not due before the change");
        assert!(book.adopt_timezone(60));
        assert_eq!(
            run(&mut book, 2 * HOUR),
            1,
            "runs straight after the change"
        );
        assert_eq!(
            book.schedules[0].next_run_at,
            Timestamp(24 * HOUR + 90 * 60_000),
            "then 02:30 by the new clock the next day"
        );

        // Fall back: at 02:00 the clock returns to 01:00, so 01:30 comes twice.
        let mut book = ScheduleBook::default();
        create_in_book(
            &mut book,
            "Autumn",
            "every day at 1:30",
            "Hi",
            None,
            Timestamp(0),
            60,
        )
        .expect("create");
        let first = 30 * 60_000;
        assert_eq!(book.schedules[0].next_run_at, Timestamp(first));
        assert_eq!(run(&mut book, first), 1, "the first 01:30");
        assert!(book.adopt_timezone(0));
        assert_eq!(
            run(&mut book, first + HOUR),
            0,
            "the second 01:30 does not run again"
        );
        assert_eq!(
            book.schedules[0].next_run_at,
            Timestamp(24 * HOUR + 90 * 60_000),
            "next is 01:30 by the new clock the next day"
        );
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
                0,
            )
            .expect("create");
        }
        // Sovra was closed at 9:00 and opened at 10:30.
        let late = Timestamp(10 * HOUR + 30 * 60_000);
        let effect = tick(&mut book, late);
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
            0,
        )
        .expect("create");
        let effect = tick(&mut book, Timestamp(9 * HOUR + 59 * 60_000));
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
        let tz = 240;
        let now = from_civil(friday, 22, 0, tz);
        let once_at = |phrase: &str| match parse_cadence(phrase, now, tz) {
            Ok(ScheduleCadence::Once { delay_ms }) => Timestamp(now.0 + delay_ms),
            other => panic!("{phrase} became {other:?}"),
        };
        let coming_midnight = from_civil(friday + 1, 0, 0, tz);
        assert_eq!(once_at("tonight at 12"), coming_midnight);
        assert_eq!(once_at("tonight at midnight"), coming_midnight);
        assert_eq!(once_at("today at midnight"), coming_midnight);
        assert_eq!(
            once_at("tonight at 12:30"),
            from_civil(friday + 1, 0, 30, tz)
        );
        assert_eq!(
            once_at("tomorrow night at 12"),
            from_civil(friday + 2, 0, 0, tz)
        );
        assert_eq!(once_at("tonight at 11"), from_civil(friday, 23, 0, tz));
        assert!(
            parse_cadence("today at 12", now, tz).is_err(),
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
            let refused = parse_cadence(phrase, Timestamp(0), 0);
            assert!(refused.is_err(), "{phrase} became {refused:?}");
        }
        let several =
            parse_cadence("Mondays and Fridays at 9", Timestamp(0), 0).expect_err("several days");
        assert!(several.0.contains("one task for each day"), "{several}");
        let except = parse_cadence("every day except Sunday", Timestamp(0), 0).expect_err("except");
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

    /// Regression: "tomorrow at 9" was a fixed delay, so across a daylight
    /// saving change it ran at 8 or 10 by the clock. It now follows the clock
    /// like a daily task, while "in 3 hours" stays an amount of time.
    #[test]
    fn a_dated_one_off_follows_a_clock_change_but_a_delay_does_not() {
        let mut book = ScheduleBook::default();
        let now = Timestamp(0);
        let dated = create_in_book(&mut book, "Call", "tomorrow at 9", "Call", None, now, 60)
            .expect("dated");
        let delay =
            create_in_book(&mut book, "Tea", "in 3 hours", "Tea", None, now, 60).expect("delay");
        assert_eq!(dated.next_run_at, from_civil(1, 9, 0, 60));
        assert!(book.adopt_timezone(120));
        assert_eq!(book.schedules[0].next_run_at, from_civil(1, 9, 0, 120));
        let wall = civil_clock(book.schedules[0].next_run_at, 120);
        assert_eq!((wall.hour, wall.minute), (9, 0));
        assert_eq!(book.schedules[1].next_run_at, delay.next_run_at);

        // A saved book from before this change reads back as a delay.
        let mut old = serde_json::to_value(&book.schedules[1]).expect("json");
        old.as_object_mut().expect("object").remove("wall_clock");
        let read: ScheduleItem = serde_json::from_value(old).expect("old item");
        assert_eq!(read, book.schedules[1]);
    }
}
