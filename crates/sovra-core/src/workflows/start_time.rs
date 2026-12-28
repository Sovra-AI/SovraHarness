//! When a workflow starts by the clock, in a form this module owns.
//!
//! Schedules keep their own timing type, and it grows with Schedules. A
//! workflow's identity is the hash of its stored form, so a field added there
//! must never reach in and change it. A workflow therefore stores [`StartTime`]
//! and turns it into a schedule's timing only at the moment it is scheduled.
//!
//! A start time also arrives in files Sovra did not write. Every number here is
//! bounded before any arithmetic is done with it, so an absurd date is refused
//! in plain words and never overflows.

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::definition::PLAIN;
use super::shown::in_quotes;
use crate::time_zone::{LocalTime, civil_from_days, days_from_civil, month_name};
use crate::{ScheduleCadence, Weekday};

/// The longest a start time may wait or leave between two starts: 366 days.
pub const MAX_START_GAP_MS: u64 = 366 * 86_400_000;

const MAX_START_GAP_HOURS: u32 = 366 * 24;
const MAX_START_GAP_MINUTES: u32 = MAX_START_GAP_HOURS * 60;

/// The years a one-off start may fall in. Sovra's clock arithmetic is exact
/// inside them, and nothing a person schedules falls outside.
const YEARS: std::ops::RangeInclusive<i32> = 1970..=9999;

/// A day of the week, Monday first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartDay {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl From<StartDay> for Weekday {
    fn from(day: StartDay) -> Self {
        match day {
            StartDay::Monday => Self::Monday,
            StartDay::Tuesday => Self::Tuesday,
            StartDay::Wednesday => Self::Wednesday,
            StartDay::Thursday => Self::Thursday,
            StartDay::Friday => Self::Friday,
            StartDay::Saturday => Self::Saturday,
            StartDay::Sunday => Self::Sunday,
        }
    }
}

impl From<Weekday> for StartDay {
    fn from(day: Weekday) -> Self {
        match day {
            Weekday::Monday => Self::Monday,
            Weekday::Tuesday => Self::Tuesday,
            Weekday::Wednesday => Self::Wednesday,
            Weekday::Thursday => Self::Thursday,
            Weekday::Friday => Self::Friday,
            Weekday::Saturday => Self::Saturday,
            Weekday::Sunday => Self::Sunday,
        }
    }
}

/// `part` when it is between two and `most` digits and nothing else. `parse`
/// alone would take a sign.
fn digits(part: &str, most: usize) -> Option<&str> {
    let only_digits = part.bytes().all(|byte| byte.is_ascii_digit());
    (part.len() >= 2 && part.len() <= most && only_digits).then_some(part)
}

/// A date and a time on the clock with no zone, saved as `2026-12-08T09:00`.
///
/// It is kept as the numbers that were written and is only turned into a day
/// count by [`Self::local_time`], which refuses a date that does not exist or
/// a year Sovra cannot do arithmetic with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClockTime {
    year: i32,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
}

impl ClockTime {
    /// `None` unless every part is in its range: a month from 1 to 12, a day
    /// from 1 to 31, a time on the clock and a year that is not negative.
    /// Whether the date exists is [`Self::local_time`]'s business, so the
    /// checker can say so in plain words.
    pub fn new(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> Option<Self> {
        let in_range = year >= 0
            && (1..=12).contains(&month)
            && (1..=31).contains(&day)
            && hour <= 23
            && minute <= 59;
        in_range.then_some(Self {
            year,
            month,
            day,
            hour,
            minute,
        })
    }

    /// Reads `2026-12-08T09:00` and nothing looser: a file that writes one
    /// moment two ways would give one workflow two hashes.
    pub fn parse(text: &str) -> Option<Self> {
        let (date, clock) = text.split_once('T')?;
        let mut date = date.split('-');
        let (year, month, day) = (date.next()?, date.next()?, date.next()?);
        if date.next().is_some() {
            return None;
        }
        let (hour, minute) = clock.split_once(':')?;
        let two = |part: &str| digits(part, 2)?.parse::<u8>().ok();
        let time = Self::new(
            digits(year, 10)?.parse().ok()?,
            two(month)?,
            two(day)?,
            two(hour)?,
            two(minute)?,
        )?;
        (time.words() == text).then_some(time)
    }

    /// `2026-12-08T09:00`: the one way this moment is written.
    pub fn words(self) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute
        )
    }

    /// This moment as a person reads it: "8 December 2026 at 9:00". A box for a
    /// time takes it back like this ([`typed_moment`](super::typed_moment)).
    pub fn said(self) -> String {
        format!(
            "{} {} {:04} at {}:{:02}",
            self.day,
            month_name(i64::from(self.month)),
            self.year,
            self.hour,
            self.minute
        )
    }

    /// This moment as Schedules keep it. `None` for a date that does not exist
    /// (30 February) and for a year outside 1970 to 9999, where turning a date
    /// into an instant could overflow.
    pub fn local_time(self) -> Option<LocalTime> {
        if !YEARS.contains(&self.year) {
            return None;
        }
        let date = (
            i64::from(self.year),
            i64::from(self.month),
            i64::from(self.day),
        );
        let days = days_from_civil(date.0, date.1, date.2);
        (civil_from_days(days) == date).then(|| LocalTime::new(days, self.hour, self.minute))
    }

    /// The moment a schedule holds, when it is one a workflow may start at.
    pub fn from_local_time(time: LocalTime) -> Option<Self> {
        // Days are bounded before any arithmetic: the year 9999 ends before
        // day 2,932,897, and a schedule can hold any day count at all.
        if !(0..2_932_897).contains(&time.days) {
            return None;
        }
        let (year, month, day) = civil_from_days(time.days);
        let found = Self::new(
            i32::try_from(year).ok()?,
            u8::try_from(month).ok()?,
            u8::try_from(day).ok()?,
            time.hour,
            time.minute,
        )?;
        found.local_time().map(|_| found)
    }
}

impl Serialize for ClockTime {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.words())
    }
}

impl<'de> Deserialize<'de> for ClockTime {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| {
            // A file can hold anything here, so only the start of it is shown.
            let shown: String = text.chars().take(40).collect();
            D::Error::custom(format!(
                "{PLAIN}This workflow's start time ({}) is not a time Sovra can read. \
                 Write it like 2026-12-08T09:00.",
                in_quotes(&shown)
            ))
        })
    }
}

/// When a workflow starts by the clock.
///
/// The stored form is this type's own. It happens to read like a schedule's
/// timing today, and it is pinned by a test so that it stays as it is whatever
/// Schedules add later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum StartTime {
    Daily {
        hour: u8,
        minute: u8,
    },
    /// Monday to Friday.
    Weekdays {
        hour: u8,
        minute: u8,
    },
    Weekly {
        weekday: StartDay,
        hour: u8,
        minute: u8,
    },
    EveryHours {
        hours: u32,
    },
    EveryMinutes {
        minutes: u32,
    },
    /// Every `every_ms` from the moment the workflow is turned on, for
    /// `window_ms`.
    EveryFor {
        every_ms: u64,
        window_ms: u64,
    },
    /// Once, `delay_ms` after the workflow is turned on.
    Once {
        delay_ms: u64,
    },
    /// Once, at a date and a time on the person's own clock.
    OnceAt {
        at: ClockTime,
    },
}

impl StartTime {
    /// Why this start time cannot be used, in words that finish "This
    /// workflow's start time cannot be used: …". `None` when it can.
    pub fn fault(self) -> Option<&'static str> {
        let off_the_clock = |hour: u8, minute: u8| hour > 23 || minute > 59;
        match self {
            Self::Daily { hour, minute }
            | Self::Weekdays { hour, minute }
            | Self::Weekly { hour, minute, .. } => {
                off_the_clock(hour, minute).then_some("that is not a time on the clock")
            }
            Self::EveryHours { hours: 0 } => Some("it must repeat at least an hour apart"),
            Self::EveryMinutes { minutes: 0 } => Some("it must repeat at least a minute apart"),
            Self::EveryHours { hours } => {
                (hours > MAX_START_GAP_HOURS).then_some("it must repeat at least once a year")
            }
            Self::EveryMinutes { minutes } => {
                (minutes > MAX_START_GAP_MINUTES).then_some("it must repeat at least once a year")
            }
            Self::EveryFor {
                every_ms,
                window_ms,
            } => {
                if every_ms < 60_000 || window_ms < every_ms {
                    Some("it must repeat at least a minute apart, for at least that long")
                } else if window_ms > MAX_START_GAP_MS {
                    Some("it must stop repeating within a year")
                } else {
                    None
                }
            }
            Self::Once { delay_ms } => (delay_ms > MAX_START_GAP_MS)
                .then_some("it cannot start more than a year after it is switched on"),
            Self::OnceAt { at } => at
                .local_time()
                .is_none()
                .then_some("that is not a date Sovra can use"),
        }
    }

    /// How often this can start a workflow in one day, at the most. The day the
    /// clock goes back is an hour longer, and is not counted here.
    pub fn most_starts_in_a_day(self) -> u64 {
        const DAY_MS: u64 = 86_400_000;
        match self {
            Self::Daily { .. }
            | Self::Weekdays { .. }
            | Self::Weekly { .. }
            | Self::Once { .. }
            | Self::OnceAt { .. } => 1,
            Self::EveryHours { hours } => 24_u64.div_ceil(u64::from(hours).max(1)),
            Self::EveryMinutes { minutes } => 1_440_u64.div_ceil(u64::from(minutes).max(1)),
            Self::EveryFor {
                every_ms,
                window_ms,
            } => {
                let every_ms = every_ms.max(1);
                DAY_MS.div_ceil(every_ms).min(window_ms / every_ms)
            }
        }
    }

    /// This start time as a schedule's timing. `None` when [`Self::fault`]
    /// finds something wrong with it, so nothing downstream ever does
    /// arithmetic on a number the checker would have refused.
    pub fn to_cadence(self) -> Option<ScheduleCadence> {
        if self.fault().is_some() {
            return None;
        }
        Some(match self {
            Self::Daily { hour, minute } => ScheduleCadence::Daily { hour, minute },
            Self::Weekdays { hour, minute } => ScheduleCadence::Weekdays { hour, minute },
            Self::Weekly {
                weekday,
                hour,
                minute,
            } => ScheduleCadence::Weekly {
                weekday: weekday.into(),
                hour,
                minute,
            },
            Self::EveryHours { hours } => ScheduleCadence::EveryHours { hours },
            Self::EveryMinutes { minutes } => ScheduleCadence::EveryMinutes { minutes },
            Self::EveryFor {
                every_ms,
                window_ms,
            } => ScheduleCadence::EveryFor {
                every_ms: i64::try_from(every_ms).ok()?,
                window_ms: i64::try_from(window_ms).ok()?,
            },
            Self::Once { delay_ms } => ScheduleCadence::Once {
                delay_ms: i64::try_from(delay_ms).ok()?,
            },
            Self::OnceAt { at } => ScheduleCadence::OnceAt {
                at: at.local_time()?,
            },
        })
    }

    /// A schedule's timing as a workflow's start time. `None` when the
    /// schedule holds a timing no workflow may have.
    pub fn from_cadence(cadence: ScheduleCadence) -> Option<Self> {
        let start = match cadence {
            ScheduleCadence::Daily { hour, minute } => Self::Daily { hour, minute },
            ScheduleCadence::Weekdays { hour, minute } => Self::Weekdays { hour, minute },
            ScheduleCadence::Weekly {
                weekday,
                hour,
                minute,
            } => Self::Weekly {
                weekday: weekday.into(),
                hour,
                minute,
            },
            ScheduleCadence::EveryHours { hours } => Self::EveryHours { hours },
            ScheduleCadence::EveryMinutes { minutes } => Self::EveryMinutes { minutes },
            ScheduleCadence::EveryFor {
                every_ms,
                window_ms,
            } => Self::EveryFor {
                every_ms: u64::try_from(every_ms).ok()?,
                window_ms: u64::try_from(window_ms).ok()?,
            },
            ScheduleCadence::Once { delay_ms } => Self::Once {
                delay_ms: u64::try_from(delay_ms).ok()?,
            },
            ScheduleCadence::OnceAt { at } => Self::OnceAt {
                at: ClockTime::from_local_time(at)?,
            },
        };
        start.fault().is_none().then_some(start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> ClockTime {
        ClockTime::parse(text).unwrap()
    }

    /// The stored form, written out. A change to Schedules cannot move it; a
    /// change here that moves it changes the hash of every workflow that
    /// starts by the clock, and must not be made.
    #[test]
    fn the_stored_form_of_a_start_time_is_pinned() {
        let pinned = [
            (
                StartTime::Daily { hour: 7, minute: 5 },
                r#"{"daily":{"hour":7,"minute":5}}"#,
            ),
            (
                StartTime::Weekdays { hour: 9, minute: 0 },
                r#"{"weekdays":{"hour":9,"minute":0}}"#,
            ),
            (
                StartTime::Weekly {
                    weekday: StartDay::Friday,
                    hour: 16,
                    minute: 30,
                },
                r#"{"weekly":{"weekday":"friday","hour":16,"minute":30}}"#,
            ),
            (
                StartTime::EveryHours { hours: 4 },
                r#"{"every_hours":{"hours":4}}"#,
            ),
            (
                StartTime::EveryMinutes { minutes: 10 },
                r#"{"every_minutes":{"minutes":10}}"#,
            ),
            (
                StartTime::EveryFor {
                    every_ms: 60_000,
                    window_ms: 600_000,
                },
                r#"{"every_for":{"every_ms":60000,"window_ms":600000}}"#,
            ),
            (
                StartTime::Once { delay_ms: 5_000 },
                r#"{"once":{"delay_ms":5000}}"#,
            ),
            (
                StartTime::OnceAt {
                    at: at("2026-12-08T09:00"),
                },
                r#"{"once_at":{"at":"2026-12-08T09:00"}}"#,
            ),
        ];
        for (start, saved) in pinned {
            assert_eq!(serde_json::to_string(&start).unwrap(), saved);
            assert_eq!(serde_json::from_str::<StartTime>(saved).unwrap(), start);
        }
        let days: Vec<String> = [
            StartDay::Monday,
            StartDay::Tuesday,
            StartDay::Wednesday,
            StartDay::Thursday,
            StartDay::Friday,
            StartDay::Saturday,
            StartDay::Sunday,
        ]
        .iter()
        .map(|day| serde_json::to_string(day).unwrap())
        .collect();
        assert_eq!(
            days.join(" "),
            r#""monday" "tuesday" "wednesday" "thursday" "friday" "saturday" "sunday""#
        );
    }

    #[test]
    fn a_start_time_refuses_a_part_it_does_not_keep() {
        for odd in [
            r#"{"daily":{"hour":7,"minute":5,"second":1}}"#,
            r#"{"once_at":{"at":"2026-12-08T09:00","zone":"UTC"}}"#,
            r#"{"hourly":{}}"#,
            r#"{"once":{"delay_ms":-5}}"#,
        ] {
            assert!(serde_json::from_str::<StartTime>(odd).is_err(), "{odd}");
        }
    }

    #[test]
    fn a_time_on_the_clock_is_written_one_way() {
        assert_eq!(at("2026-12-08T09:00").words(), "2026-12-08T09:00");
        assert_eq!(at("0900-01-31T23:59").words(), "0900-01-31T23:59");
        for bad in [
            "",
            "2026-12-8T9:00",
            "2026-12-08 09:00",
            "2026-12-08T09:00:00",
            "2026-12-08T9:00",
            "2026-13-08T09:00",
            "2026-12-32T09:00",
            "2026-12-08T24:00",
            "2026-12-08T09:60",
            "-2026-12-08T09:00",
            "+2026-12-08T09:00",
            "02026-12-08T09:00",
            "2026-12-08-01T09:00",
            "9223372036854775807-01-01T00:00",
            "99999999999-01-01T00:00",
            "２０２６-12-08T09:00",
        ] {
            assert_eq!(ClockTime::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_a_real_date_in_range_becomes_a_moment() {
        assert!(at("2026-12-08T09:00").local_time().is_some());
        assert!(at("2028-02-29T00:00").local_time().is_some());
        assert!(at("9999-12-31T23:59").local_time().is_some());
        for never in [
            "2026-02-30T09:00",
            "2027-02-29T09:00",
            "1969-12-31T23:59",
            "10000-01-01T00:00",
            "1000000000-01-01T00:00",
            "2147483647-12-31T23:59",
        ] {
            let time = at(never);
            assert_eq!(time.local_time(), None, "{never}");
            assert_eq!(
                StartTime::OnceAt { at: time }.fault(),
                Some("that is not a date Sovra can use"),
                "{never}"
            );
            assert_eq!(StartTime::OnceAt { at: time }.to_cadence(), None);
        }
    }

    #[test]
    fn a_start_time_becomes_a_schedule_timing_and_comes_back() {
        let starts = [
            StartTime::Daily { hour: 7, minute: 5 },
            StartTime::Weekdays { hour: 9, minute: 0 },
            StartTime::Weekly {
                weekday: StartDay::Sunday,
                hour: 0,
                minute: 0,
            },
            StartTime::EveryHours { hours: 4 },
            StartTime::EveryMinutes { minutes: 1 },
            StartTime::EveryFor {
                every_ms: 60_000,
                window_ms: MAX_START_GAP_MS,
            },
            StartTime::Once { delay_ms: 0 },
            StartTime::OnceAt {
                at: at("2026-12-08T09:00"),
            },
        ];
        for start in starts {
            assert_eq!(start.fault(), None, "{start:?}");
            let cadence = start.to_cadence().unwrap();
            assert_eq!(StartTime::from_cadence(cadence), Some(start));
        }
        // What a schedule may hold and a workflow may not does not come across.
        for cadence in [
            ScheduleCadence::Once { delay_ms: -1 },
            ScheduleCadence::Once { delay_ms: i64::MAX },
            ScheduleCadence::EveryHours { hours: 0 },
            ScheduleCadence::OnceAt {
                at: LocalTime::new(i64::MAX, 0, 0),
            },
            ScheduleCadence::OnceAt {
                at: LocalTime::new(-1, 0, 0),
            },
        ] {
            assert_eq!(StartTime::from_cadence(cadence), None, "{cadence:?}");
        }
    }

    #[test]
    fn a_start_time_out_of_bounds_says_why_and_is_never_scheduled() {
        let faults = [
            (
                StartTime::Daily {
                    hour: 25,
                    minute: 0,
                },
                "that is not a time on the clock",
            ),
            (
                StartTime::EveryHours { hours: 0 },
                "it must repeat at least an hour apart",
            ),
            (
                StartTime::EveryHours { hours: u32::MAX },
                "it must repeat at least once a year",
            ),
            (
                StartTime::EveryMinutes { minutes: 0 },
                "it must repeat at least a minute apart",
            ),
            (
                StartTime::EveryMinutes { minutes: u32::MAX },
                "it must repeat at least once a year",
            ),
            (
                StartTime::EveryFor {
                    every_ms: 1,
                    window_ms: 1,
                },
                "it must repeat at least a minute apart, for at least that long",
            ),
            (
                StartTime::EveryFor {
                    every_ms: 60_000,
                    window_ms: u64::MAX,
                },
                "it must stop repeating within a year",
            ),
            (
                StartTime::Once { delay_ms: u64::MAX },
                "it cannot start more than a year after it is switched on",
            ),
        ];
        for (start, fault) in faults {
            assert_eq!(start.fault(), Some(fault), "{start:?}");
            assert_eq!(start.to_cadence(), None, "{start:?}");
        }
    }
}
