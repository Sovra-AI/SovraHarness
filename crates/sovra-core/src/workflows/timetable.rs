//! When the workflows that are on start by the clock.
//!
//! One [`Timetable`] for each workflow: the next time it starts, and the
//! starts that did not happen. It is saved, and the next time is saved before
//! it comes. So a Sovra that is closed at any point asks for the same time
//! again when it is opened, and the store says whether that time had started
//! its run already ([`TriggerEventId::at_a_time`](super::TriggerEventId::at_a_time)).
//!
//! - **The times are those of Schedules.** Nothing here knows a weekday or
//!   what the clocks do in spring: [`crate::schedules`] says when the next
//!   time is.
//! - **The first time is after the workflow was turned on**, never one before.
//! - **Times that were missed start one run**, however many there were. It is
//!   the run of the last of them, and the others are written down.
//! - **A clock that is wrong for a moment starts nothing.** A computer may
//!   begin in 1970, or a year ahead, and put its clock right a few seconds
//!   later. [`ClockWatch`] says when the clock has run evenly for long enough
//!   to go by.
//!
//! Pure: the moment, the zone and the time a computer has been running are
//! handed in.

use std::collections::BTreeSet;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};

use super::definition::WorkflowId;
use super::run::NotRunReason;
use super::start_time::StartTime;
use crate::ScheduleCadence;
use crate::memory::Timestamp;
use crate::records::RecordRow;
use crate::schedules::{Weekday, clock, next_on_a_new_day, next_run_after, next_step};
use crate::time_zone::{LocalTime, LocalZone, civil_from_days, month_name};
use crate::workflow_runs::WhyWaiting;

/// The kind of the saved record that holds one workflow's [`Timetable`].
pub const TIMETABLE_RECORD: &str = "workflow_times";

/// Said of a start that did not happen because everything was stopped.
pub const EVERYTHING_WAS_STOPPED: &str = "Every workflow was stopped then.";

/// How many starts that did not happen are kept for one workflow. The oldest
/// go first.
pub const MAX_NOT_STARTED_KEPT: usize = 50;

/// How long the clock must have run evenly before anything starts by it. A
/// computer that wakes or is turned on asks for the time within seconds.
pub const CLOCK_SETTLES: Duration = Duration::from_mins(1);

/// How far the clock may move from one look to the next, beyond the time that
/// passed, before it counts as having been changed. A time service that puts
/// it right by a second now and then changes nothing, however often it does.
const CLOCK_IS_OFF_BY_MS: i64 = 30_000;

/// 1 January 2026. No workflow is older, so a clock that says less has not
/// been set yet.
const NOTHING_IS_OLDER: Timestamp = Timestamp(1_767_225_600_000);

/// How many times it had to wait are remembered. The oldest are forgotten
/// first, and what came due in them is then said as if Sovra had been closed.
const MAX_HELD_TIMES: usize = 200;

/// How late a start may be without a reason being given for it. The clock
/// settles meanwhile, and many that are due at once start one after another.
const LATE_BY_ITSELF_MS: i64 = 5 * 60_000;

/// How far back the last of many missed times is looked for. A time that
/// comes once a week came twice in it.
const LOOK_BACK_MS: i64 = 16 * 86_400_000;

// ---------------------------------------------------------------------------
// The clock
// ---------------------------------------------------------------------------

/// Whether the computer's clock can be gone by.
///
/// It compares what the clock says with how long the computer has been
/// running since the last look. When the two do not agree, the clock was set,
/// or the computer slept, and it waits until they have agreed for a while.
#[derive(Debug, Clone)]
pub struct ClockWatch {
    settles: Duration,
    last: Option<(Timestamp, Duration)>,
    /// When the clock began to run evenly, by how long the computer had been
    /// running.
    even_since: Duration,
}

/// What a look at the clock came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockIs {
    /// It has run evenly for long enough. What is due may start.
    Even,
    /// It was set a moment ago, the computer has just woken, or Sovra has
    /// just been opened. Nothing starts before a look this much later.
    Settling { look_again: Duration },
    /// It says a moment before there were workflows, so it is not set.
    NotSet,
}

impl ClockWatch {
    /// `settles` is [`CLOCK_SETTLES`] in a running Sovra.
    pub fn new(settles: Duration) -> Self {
        Self {
            settles,
            last: None,
            even_since: Duration::ZERO,
        }
    }

    /// Looks at the clock. `running` is any measure of time that nobody can
    /// set, and only grows.
    pub fn look(&mut self, now: Timestamp, running: Duration) -> ClockIs {
        let as_expected = self.last.is_some_and(|(then, had_run)| {
            let passed = running.saturating_sub(had_run).as_millis();
            let expected = then
                .0
                .saturating_add(i64::try_from(passed).unwrap_or(i64::MAX));
            now.0.saturating_sub(expected).saturating_abs() < CLOCK_IS_OFF_BY_MS
        });
        self.last = Some((now, running));
        if !as_expected {
            self.even_since = running;
        }
        if now < NOTHING_IS_OLDER {
            return ClockIs::NotSet;
        }
        let even_for = running.saturating_sub(self.even_since);
        match self.settles.checked_sub(even_for) {
            Some(left) if !left.is_zero() => ClockIs::Settling { look_again: left },
            Some(_) | None => ClockIs::Even,
        }
    }
}

// ---------------------------------------------------------------------------
// One workflow
// ---------------------------------------------------------------------------

/// A workflow that is on and starts by the clock, as the person turned it on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetTime {
    pub start: StartTime,
    /// When it was turned on.
    pub since: Timestamp,
}

/// One time a workflow starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Turn {
    /// The moment, which is also the name of the event that starts the run.
    at: Timestamp,
    /// The same as a time on the clock, for a start time that is one. It
    /// stays what it is when the zone changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clock: Option<LocalTime>,
}

/// What a person turned on, and when it starts next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Plan {
    start: StartTime,
    /// The turning on it belongs to. Turning on again is another plan.
    since: Timestamp,
    /// What "every two hours" and "in ten minutes" are counted from: the
    /// moment it was turned on, by a clock that can be gone by.
    from: Timestamp,
    /// `None` when no time is left.
    next: Option<Turn>,
    /// The time of the last run it started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ran: Option<Timestamp>,
}

/// Times that passed, from the first to the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Passed {
    first: Timestamp,
    before_last: Option<Timestamp>,
    last: Turn,
}

impl Plan {
    fn open(on: SetTime, zone: &LocalZone, now: Timestamp, from_now: bool) -> Self {
        // A turn-on the clock puts in 1970 or in the future was made while
        // the clock was wrong. What it is counted from is then now.
        let believed = !from_now && on.since >= NOTHING_IS_OLDER && on.since <= now;
        let mut plan = Self {
            start: on.start,
            since: on.since,
            from: if believed { on.since } else { now },
            next: None,
            ran: None,
        };
        plan.next = match on.start.to_cadence() {
            Some(cadence @ ScheduleCadence::Once { .. }) => Some(Turn {
                at: next_run_after(cadence, zone, plan.from),
                clock: None,
            }),
            Some(ScheduleCadence::OnceAt { at }) => Some(Turn {
                at: zone.instant(at),
                clock: Some(at),
            })
            .filter(|turn| turn.at > plan.from),
            Some(_) => plan.turn_after(zone, plan.from),
            None => None,
        };
        plan
    }

    fn is_for(&self, on: SetTime) -> bool {
        self.start == on.start && self.since == on.since
    }

    /// The first time after `after` of a start time that repeats. `None` for
    /// one that comes once, and when its time is over.
    fn turn_after(&self, zone: &LocalZone, after: Timestamp) -> Option<Turn> {
        let cadence = self.start.to_cadence()?;
        if let Some(step) = cadence.step_ms() {
            let at = next_step(self.from, step, after);
            return self
                .until()
                .is_none_or(|end| at <= end)
                .then_some(Turn { at, clock: None });
        }
        // Never twice for one day on the person's clock, as after a move.
        let ran_on: BTreeSet<i64> = self.ran.iter().map(|ran| zone.local(*ran).days).collect();
        match cadence {
            ScheduleCadence::Daily { .. }
            | ScheduleCadence::Weekdays { .. }
            | ScheduleCadence::Weekly { .. } => {
                next_on_a_new_day(cadence, zone, after, None, &ran_on).map(|(clock, at)| Turn {
                    at,
                    clock: Some(clock),
                })
            }
            ScheduleCadence::EveryHours { .. }
            | ScheduleCadence::EveryMinutes { .. }
            | ScheduleCadence::EveryFor { .. }
            | ScheduleCadence::Once { .. }
            | ScheduleCadence::OnceAt { .. } => None,
        }
    }

    /// The last moment of a start time that repeats for a while.
    fn until(&self) -> Option<Timestamp> {
        match self.start.to_cadence()? {
            ScheduleCadence::EveryFor { window_ms, .. } => {
                Some(Timestamp(self.from.0.saturating_add(window_ms)))
            }
            ScheduleCadence::Daily { .. }
            | ScheduleCadence::Weekdays { .. }
            | ScheduleCadence::Weekly { .. }
            | ScheduleCadence::EveryHours { .. }
            | ScheduleCadence::EveryMinutes { .. }
            | ScheduleCadence::Once { .. }
            | ScheduleCadence::OnceAt { .. } => None,
        }
    }

    /// Keeps a time on the clock where it is on the clock when the person's
    /// zone changes, as Schedules does: 8:00 stays 8:00. A time whose moment
    /// has passed already stays due, whatever the zone is now.
    fn follow_zone(&mut self, zone: &LocalZone, now: Timestamp) {
        let Some(next) = self.next else { return };
        let Some(clock) = next.clock else { return };
        if next.at <= now || zone.instant(clock) == next.at {
            return;
        }
        self.next = match self.start {
            StartTime::OnceAt { .. } => Some(Turn {
                at: zone.instant(clock),
                clock: Some(clock),
            }),
            StartTime::Daily { .. }
            | StartTime::Weekdays { .. }
            | StartTime::Weekly { .. }
            | StartTime::EveryHours { .. }
            | StartTime::EveryMinutes { .. }
            | StartTime::EveryFor { .. }
            | StartTime::Once { .. } => self.turn_after(zone, now),
        };
    }

    /// Plans again when the plan was made by a clock that was ahead and has
    /// been put right since.
    ///
    /// A clock that is set back a little changes nothing: the times it goes
    /// over again have been dealt with. But no plan is ever more than two
    /// times ahead, so one that is was made by a clock that was far ahead,
    /// and the workflow would not start until then. A time that did start a
    /// run starts no other: the store holds it to that.
    fn follow_clock(&mut self, zone: &LocalZone, now: Timestamp) {
        let Some(next) = self.next else { return };
        match self.start {
            StartTime::Daily { .. }
            | StartTime::Weekdays { .. }
            | StartTime::Weekly { .. }
            | StartTime::EveryHours { .. }
            | StartTime::EveryMinutes { .. } => {
                let mut again = self.clone();
                again.from = self.from.min(now);
                let Some(first) = again.turn_after(zone, now) else {
                    return;
                };
                let second = again.turn_after(zone, first.at);
                if second.is_some_and(|second| next.at > second.at) {
                    again.next = Some(first);
                    *self = again;
                }
            }
            // Counted from the moment it was turned on, and nothing has
            // started yet: it is counted from now.
            StartTime::EveryFor { .. } | StartTime::Once { .. } => {
                let ahead = self.from.0.saturating_sub(now.0);
                if self.ran.is_none() && ahead > CLOCK_IS_OFF_BY_MS {
                    let on = SetTime {
                        start: self.start,
                        since: self.since,
                    };
                    *self = Self::open(on, zone, now, true);
                }
            }
            // It is the date the person chose, whatever the clock says.
            StartTime::OnceAt { .. } => {}
        }
    }

    /// The times from the next one up to `now`, when it has come.
    fn passed(&self, zone: &LocalZone, now: Timestamp) -> Option<Passed> {
        let first = self.next.filter(|next| next.at <= now)?;
        let mut passed = Passed {
            first: first.at,
            before_last: None,
            last: first,
        };
        let Some(cadence) = self.start.to_cadence() else {
            return Some(passed);
        };
        if let Some(step) = cadence.step_ms() {
            let end = self.until().map_or(now, |end| end.min(now));
            let steps = end.0.saturating_sub(first.at.0).max(0) / step;
            if steps > 0 {
                let at = |steps: i64| Timestamp(first.at.0.saturating_add(steps * step));
                passed.before_last = Some(at(steps - 1));
                passed.last = Turn {
                    at: at(steps),
                    clock: None,
                };
            }
            return Some(passed);
        }
        // It was written down in another zone, and its run may have started
        // before Sovra was closed. It is asked for as it was written down.
        if first
            .clock
            .is_some_and(|clock| zone.instant(clock) != first.at)
        {
            return Some(passed);
        }
        // Years of them need not be counted to find the last one.
        let mut after = first.at.max(Timestamp(now.0.saturating_sub(LOOK_BACK_MS)));
        while let Some(turn) = self.turn_after(zone, after).filter(|turn| turn.at <= now) {
            passed.before_last = Some(passed.last.at);
            passed.last = turn;
            after = turn.at;
        }
        Some(passed)
    }
}

// ---------------------------------------------------------------------------
// Open, and still not able to start anything
// ---------------------------------------------------------------------------

/// What kept a Sovra that was open from starting anything at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeldUp {
    Locked,
    /// Nobody was signed in.
    SignedOut,
    /// Said of several times: at some of them it was locked or nobody was
    /// signed in, and at others it was not open, or one came after the other.
    InPart,
}

/// When Sovra was open and workflows had to wait. It is known for as long as
/// Sovra is open and is not saved.
#[derive(Debug, Clone, Default)]
pub struct HeldTimes(Vec<HeldTime>);

#[derive(Debug, Clone, Copy)]
struct HeldTime {
    from: Timestamp,
    until: Timestamp,
    why: HeldUp,
}

impl HeldTimes {
    /// Notes why workflows had to wait from one moment until another. The
    /// moments in which Sovra starts or moves its data are not worth a word.
    pub fn note(&mut self, from: Timestamp, until: Timestamp, why: WhyWaiting) {
        let why = match why {
            WhyWaiting::Locked => HeldUp::Locked,
            WhyWaiting::SignedOut => HeldUp::SignedOut,
            WhyWaiting::MovingData | WhyWaiting::StartingUp => return,
        };
        self.0.push(HeldTime { from, until, why });
        let over = self.0.len().saturating_sub(MAX_HELD_TIMES);
        self.0.drain(..over);
    }

    /// What held up the times from `first` to `last`. `None` when nothing is
    /// known of it: Sovra was most likely closed.
    fn at(&self, first: Timestamp, last: Timestamp) -> Option<HeldUp> {
        let one = self
            .0
            .iter()
            .find(|held| held.from <= first && last <= held.until);
        if let Some(one) = one {
            return Some(one.why);
        }
        self.0
            .iter()
            .any(|held| held.from <= last && first <= held.until)
            .then_some(HeldUp::InPart)
    }

    /// What held up this one time.
    pub fn at_time(&self, due_at: Timestamp) -> Option<HeldUp> {
        self.at(due_at, due_at)
    }
}

/// Why nothing started, as the beginning of a sentence. Of a Sovra that was
/// not open it sees only that the time has passed: a clock that was set
/// forward, or others that went first, look the same.
const fn why_nothing_started(held: Option<HeldUp>) -> &'static str {
    match held {
        Some(HeldUp::Locked) => "Sovra was locked",
        Some(HeldUp::SignedOut) => "Nobody was signed in to Sovra",
        Some(HeldUp::InPart) => {
            "Most likely Sovra was closed or locked, nobody was signed in, or the computer was \
             asleep"
        }
        None => "Most likely Sovra was closed or the computer was asleep",
    }
}

/// Why a start did not happen at its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhyNotStarted {
    /// The run before it had not ended, and the workflow skips one then.
    StillGoing,
    /// A person had stopped every workflow.
    EverythingStopped,
    DailyLimit,
    QueueFull,
    /// It was turned off after Sovra last looked.
    TurnedOff,
    /// The version that was turned on can no longer be read.
    NoVersion,
    /// Sovra tried and could not.
    CouldNot,
    /// Sovra was not there to start it, and a later time makes up for this
    /// one. It was closed or the computer asleep, or the clock was set forward
    /// past it. `since` is the first time in a row that was missed. `held` is
    /// what kept a Sovra that was open from starting them.
    Missed {
        since: Timestamp,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        held: Option<HeldUp>,
    },
    /// As [`Self::Missed`], and the time the workflow was to repeat for was
    /// over when Sovra was opened, so nothing makes up for it.
    MissedAndOver {
        since: Timestamp,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        held: Option<HeldUp>,
    },
}

impl From<NotRunReason> for WhyNotStarted {
    fn from(why: NotRunReason) -> Self {
        match why {
            NotRunReason::DailyLimit => Self::DailyLimit,
            NotRunReason::QueueFull => Self::QueueFull,
        }
    }
}

/// A start that did not happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotStarted {
    pub due_at: Timestamp,
    pub why: WhyNotStarted,
}

impl NotStarted {
    /// Why it did not start, in plain words.
    pub fn why_words(&self, zone: &LocalZone, now: Timestamp) -> String {
        let missed = |since: Timestamp, held: Option<HeldUp>| {
            let why = why_nothing_started(held);
            if since == self.due_at {
                format!("{why} then.")
            } else {
                format!(
                    "{why}, at this time and at every one since {}.",
                    day_and_time(since, zone, now)
                )
            }
        };
        match self.why {
            WhyNotStarted::StillGoing => {
                "The run before it was still going, so this one was skipped.".to_owned()
            }
            WhyNotStarted::EverythingStopped => EVERYTHING_WAS_STOPPED.to_owned(),
            WhyNotStarted::DailyLimit => NotRunReason::DailyLimit.words_then().to_owned(),
            WhyNotStarted::QueueFull => NotRunReason::QueueFull.words_then().to_owned(),
            WhyNotStarted::TurnedOff => "The workflow was switched off just before.".to_owned(),
            WhyNotStarted::NoVersion => "Sovra could not find the version of the workflow that \
                                         was switched on. Switch it on again."
                .to_owned(),
            WhyNotStarted::CouldNot => {
                "Sovra could not start it. Run it by hand to see why.".to_owned()
            }
            WhyNotStarted::Missed { since, held } => format!(
                "{} Missed times are made up for by one run.",
                missed(since, held)
            ),
            WhyNotStarted::MissedAndOver { since, held } => format!(
                "{} The time it was to repeat for is over, so nothing makes up for it.",
                missed(since, held)
            ),
        }
    }

    /// That it did not start, when it should have, and why.
    pub fn words(&self, zone: &LocalZone, now: Timestamp) -> String {
        format!(
            "Did not start on {}. {}",
            day_and_time(self.due_at, zone, now),
            self.why_words(zone, now)
        )
    }
}

/// How one time went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnWent {
    /// It has its run, whether that started now, waits its turn, or had
    /// started before Sovra was closed.
    Started,
    NotStarted(WhyNotStarted),
}

/// When a workflow starts next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextStart {
    At(Timestamp),
    /// This time has come, or was missed, and it starts in a moment: Sovra
    /// has just been opened or the computer has just woken, or others that
    /// were due before it go first.
    Due(Timestamp),
    /// Its last time has passed.
    Over,
    /// The date it was to start on had passed when it was turned on.
    Passed,
}

impl NextStart {
    /// Whether a start is still to come.
    pub const fn is_to_come(self) -> bool {
        match self {
            Self::At(_) | Self::Due(_) => true,
            Self::Over | Self::Passed => false,
        }
    }

    /// When it starts next, in one sentence.
    pub fn words(self, zone: &LocalZone, now: Timestamp) -> String {
        match self {
            Self::At(at) => format!("Next: {}.", day_and_time(at, zone, now)),
            Self::Due(at) => {
                let due = time_or_day(at, now, zone);
                format!("Due {due}. Starts in a moment.")
            }
            Self::Over => {
                "Its last time has passed. To have it start again, choose another time.".to_owned()
            }
            Self::Passed => {
                "The date it was to start on had already passed. Choose another one.".to_owned()
            }
        }
    }
}

/// That a run started by itself, and when it did. When that is not the minute
/// it was due, it says so, and for one that is much later also the likely
/// reason, so that nobody wonders why "every morning at 8" ran in the evening.
pub fn started_by_itself_words(
    due_at: Timestamp,
    held: Option<HeldUp>,
    started_at: Timestamp,
    zone: &LocalZone,
) -> String {
    let started = format!(
        "Started by itself at {}.",
        time_on_the_clock(started_at, zone)
    );
    if minute_of(started_at) == minute_of(due_at) {
        return started;
    }
    let due = time_or_day(due_at, started_at, zone);
    if started_at.0.saturating_sub(due_at.0) <= LATE_BY_ITSELF_MS {
        return format!("{started} It was due {due}.");
    }
    let why = why_nothing_started(held);
    format!("{started} It was due {due}. {why} then.")
}

/// The minute a moment is in, the same on every clock: zones differ by whole
/// minutes.
const fn minute_of(at: Timestamp) -> i64 {
    at.0.div_euclid(60_000)
}

/// The time `at` on the clock of `zone`, as every sentence says it: "8:00".
pub fn time_on_the_clock(at: Timestamp, zone: &LocalZone) -> String {
    let local = zone.local(at);
    clock(local.hour, local.minute)
}

/// "at 8:00" on the same day as `now`, and "on Monday 28 December at 8:00" on
/// any other.
fn time_or_day(at: Timestamp, now: Timestamp, zone: &LocalZone) -> String {
    if zone.local(at).days == zone.local(now).days {
        format!("at {}", time_on_the_clock(at, zone))
    } else {
        format!("on {}", day_and_time(at, zone, now))
    }
}

/// "Monday 28 December at 8:00", with the year when it is not this one. The
/// day is named and not "tomorrow", so that a sentence still on a screen after
/// midnight is right.
fn day_and_time(at: Timestamp, zone: &LocalZone, now: Timestamp) -> String {
    let local = zone.local(at);
    let (year, month, day) = civil_from_days(local.days);
    let (this_year, ..) = civil_from_days(zone.local(now).days);
    let year = if year == this_year {
        String::new()
    } else {
        format!(" {year}")
    };
    format!(
        "{} {day} {}{year} at {}",
        Weekday::from_unix_days(local.days).label(),
        month_name(month),
        clock(local.hour, local.minute)
    )
}

/// When one workflow starts by the clock, and the times it did not.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timetable {
    #[serde(default)]
    revision: u64,
    /// `None` until the workflow has been on at a set time. The plan of one
    /// that was turned off stays, and turning it on again is another plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plan: Option<Plan>,
    /// The oldest first, at most [`MAX_NOT_STARTED_KEPT`].
    #[serde(default, deserialize_with = "those_that_can_be_read")]
    not_started: Vec<NotStarted>,
    /// What was saved could not be read, so it is not known which times were
    /// dealt with. The next one is then after now.
    #[serde(skip)]
    lost: bool,
}

/// A reason a later Sovra added is left out, and the others are kept.
fn those_that_can_be_read<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<NotStarted>, D::Error> {
    let saved = Vec::<serde_json::Value>::deserialize(deserializer)?;
    Ok(saved
        .into_iter()
        .filter_map(|one| serde_json::from_value(one).ok())
        .collect())
}

impl Timetable {
    /// Brings the plan up to date with what the person turned on, with the
    /// zone and with the clock. Returns whether anything changed, and so has
    /// to be saved before the next time is acted on.
    ///
    /// When several times have passed, the last of them stays due and the
    /// others are written down as missed. `held` says when Sovra was open and
    /// had to wait.
    pub fn follow(
        &mut self,
        on: SetTime,
        zone: &LocalZone,
        now: Timestamp,
        held: &HeldTimes,
    ) -> bool {
        let before = self.clone();
        let mut plan = match self.plan.take() {
            Some(plan) if plan.is_for(on) => plan,
            Some(_) | None => Plan::open(on, zone, now, std::mem::take(&mut self.lost)),
        };
        plan.follow_zone(zone, now);
        plan.follow_clock(zone, now);
        if let Some(passed) = plan.passed(zone, now) {
            let since = passed.first;
            if plan.is_over(now) {
                self.note(NotStarted {
                    due_at: passed.last.at,
                    why: WhyNotStarted::MissedAndOver {
                        since,
                        held: held.at(since, passed.last.at),
                    },
                });
                plan.next = None;
            } else {
                if let Some(due_at) = passed.before_last {
                    self.note(NotStarted {
                        due_at,
                        why: WhyNotStarted::Missed {
                            since,
                            held: held.at(since, due_at),
                        },
                    });
                }
                plan.next = Some(passed.last);
            }
        }
        self.plan = Some(plan);
        *self != before
    }

    /// The time that has come and is still to be dealt with.
    pub fn due(&self, now: Timestamp) -> Option<Timestamp> {
        let next = self.plan.as_ref()?.next?;
        (next.at <= now).then_some(next.at)
    }

    /// What the plan was made for: a start is made for this turning on and no
    /// other.
    pub fn on(&self) -> Option<SetTime> {
        self.plan.as_ref().map(|plan| SetTime {
            start: plan.start,
            since: plan.since,
        })
    }

    /// Writes down how the time `turn` went, and plans the one after it.
    /// Nothing changes when `turn` is not the time that was due.
    ///
    /// The one after it may have come already: the computer may have gone to
    /// sleep while this one was being started. It is due then, like any other,
    /// and is not made up for by a run that started before it.
    pub fn dealt_with(&mut self, turn: Timestamp, went: TurnWent, zone: &LocalZone) {
        let Some(plan) = &mut self.plan else { return };
        if plan.next.is_none_or(|next| next.at != turn) {
            return;
        }
        match went {
            TurnWent::Started => plan.ran = Some(turn),
            TurnWent::NotStarted(_) => {}
        }
        plan.next = plan.turn_after(zone, turn);
        if let TurnWent::NotStarted(why) = went {
            self.note(NotStarted { due_at: turn, why });
        }
    }

    /// When it starts next. `None` when there is no plan.
    pub fn next_start(&self, now: Timestamp) -> Option<NextStart> {
        let plan = self.plan.as_ref()?;
        Some(match plan.next {
            Some(next) if next.at > now => NextStart::At(next.at),
            Some(next) => NextStart::Due(next.at),
            None if plan.ran.is_none() && matches!(plan.start, StartTime::OnceAt { .. }) => {
                let dealt_with = self
                    .not_started
                    .last()
                    .is_some_and(|last| last.due_at > plan.since);
                if dealt_with {
                    NextStart::Over
                } else {
                    NextStart::Passed
                }
            }
            None => NextStart::Over,
        })
    }

    /// The starts that did not happen, the oldest first.
    pub fn not_started(&self) -> &[NotStarted] {
        &self.not_started
    }

    /// The newest start that did not happen, when no later time has started
    /// its run.
    pub fn not_started_last(&self) -> Option<NotStarted> {
        let ran = self.plan.as_ref().and_then(|plan| plan.ran);
        self.not_started
            .last()
            .copied()
            .filter(|last| ran.is_none_or(|ran| ran < last.due_at))
    }

    /// Forgets everything but the revision: the workflow was deleted.
    pub fn forget(&mut self) {
        *self = Self {
            revision: self.revision,
            ..Self::default()
        };
    }

    fn note(&mut self, not_started: NotStarted) {
        self.not_started.push(not_started);
        let over = self.not_started.len().saturating_sub(MAX_NOT_STARTED_KEPT);
        self.not_started.drain(..over);
    }

    /// The row this is saved as, under the next revision.
    pub fn row(&mut self, id: &WorkflowId) -> Result<RecordRow, String> {
        self.revision = self.revision.saturating_add(1);
        Ok(RecordRow {
            kind: TIMETABLE_RECORD.to_owned(),
            id: id.as_str().to_owned(),
            revision: self.revision,
            sort: id.as_str().to_owned(),
            summary_json: "{}".to_owned(),
            record_json: serde_json::to_string(self).map_err(|error| error.to_string())?,
        })
    }

    /// Reads what was saved. Something that cannot be read is an empty
    /// timetable whose next time is after now: nothing starts for a time that
    /// may have had its run.
    pub fn from_json(json: &str) -> Self {
        #[derive(Deserialize)]
        struct Counted {
            revision: u64,
        }
        serde_json::from_str(json).unwrap_or_else(|_| Self {
            revision: serde_json::from_str::<Counted>(json).map_or(0, |saved| saved.revision),
            lost: true,
            ..Self::default()
        })
    }
}

impl Plan {
    /// Whether the time it repeats for is over. The last time in it may be
    /// late by one turn.
    fn is_over(&self, now: Timestamp) -> bool {
        let Some(ScheduleCadence::EveryFor { every_ms, .. }) = self.start.to_cadence() else {
            return false;
        };
        self.until()
            .is_some_and(|end| now.0 > end.0.saturating_add(every_ms))
    }
}

// ---------------------------------------------------------------------------
// All of them
// ---------------------------------------------------------------------------

/// What to do now, and when to look next.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Look {
    /// What is due, the one that was due first at the front. One time for
    /// each workflow at most.
    pub due: Vec<(WorkflowId, Timestamp)>,
    /// The first moment after now at which something comes due.
    pub next: Option<Timestamp>,
}

/// Says what is due and when to look next.
pub fn look<'a>(
    timetables: impl IntoIterator<Item = (&'a WorkflowId, &'a Timetable)>,
    now: Timestamp,
) -> Look {
    let mut look = Look::default();
    for (workflow, timetable) in timetables {
        match timetable.next_start(now) {
            Some(NextStart::At(at)) => {
                look.next = Some(look.next.map_or(at, |first| first.min(at)));
            }
            Some(NextStart::Due(at)) => look.due.push((workflow.clone(), at)),
            Some(NextStart::Over | NextStart::Passed) | None => {}
        }
    }
    look.due
        .sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    look
}

#[cfg(test)]
mod tests;
