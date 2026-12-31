//! The person's time zone and times on the clock.
//!
//! Schedules keep wall-clock intent ("9:00 on weekdays", "8 Dec at 9:00") and
//! work out the instant from the zone's own rules, so daylight saving,
//! half-hour zones and a change of zone all land on the right moment. The
//! same zone tells the AI the person's local date and time. Adapters find the
//! zone on this computer and hand it in; nothing here looks a zone up, opens
//! the zone database or reads the clock.

use jiff::tz::{AmbiguousOffset, Offset, TimeZone};
use serde::{Deserialize, Serialize};

use crate::memory::Timestamp;

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;

/// The person's time zone, as the runtime found it on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalZone {
    rules: TimeZone,
    /// False when this computer's zone could not be found and a fixed offset
    /// stands in for it. The page says so.
    found: bool,
}

impl LocalZone {
    /// A zone with its full rules, such as the one the runtime found.
    pub fn new(rules: TimeZone) -> Self {
        Self { rules, found: true }
    }

    pub fn utc() -> Self {
        Self::new(TimeZone::UTC)
    }

    /// A zone with no daylight saving, `minutes` east of UTC.
    pub fn fixed_offset(minutes: i32) -> Self {
        Self::new(fixed(minutes))
    }

    /// Stands in when this computer's zone cannot be found: the last known
    /// offset, with no daylight saving. [`Self::label`] says it is a guess.
    pub fn unknown(minutes: i32) -> Self {
        Self {
            rules: fixed(minutes),
            found: false,
        }
    }

    /// The zone's name, such as `Asia/Dubai`, when it has one.
    pub fn name(&self) -> Option<&str> {
        self.rules.iana_name()
    }

    pub fn is_found(&self) -> bool {
        self.found
    }

    /// Minutes east of UTC at `at`, by the zone's rules for that moment.
    pub fn offset_minutes_at(&self, at: Timestamp) -> i32 {
        self.offset_seconds_at(at) / 60
    }

    fn offset_seconds_at(&self, at: Timestamp) -> i32 {
        jiff::Timestamp::from_millisecond(at.0)
            .map_or(0, |instant| self.rules.to_offset(instant).seconds())
    }

    /// The time on the clock at `at`, to the minute.
    pub fn local(&self, at: Timestamp) -> LocalTime {
        let local =
            at.0.saturating_add(i64::from(self.offset_seconds_at(at)) * 1_000);
        let days = local.div_euclid(DAY_MS);
        let of_day = local.rem_euclid(DAY_MS);
        LocalTime::new(
            days,
            u8::try_from(of_day / HOUR_MS).unwrap_or(0),
            u8::try_from((of_day % HOUR_MS) / MINUTE_MS).unwrap_or(0),
        )
    }

    /// The instant a time on the clock happens. A time the clocks skip (a
    /// spring-forward gap) runs at the first moment after the gap; a time
    /// that happens twice (a fall-back fold) runs at the first of the two.
    pub fn instant(&self, local: LocalTime) -> Timestamp {
        let local_ms = local.local_ms();
        let at = |offset: Offset| Timestamp(local_ms - i64::from(offset.seconds()) * 1_000);
        let Some(civil) = local.civil() else {
            return at(Offset::UTC);
        };
        match self.rules.to_ambiguous_timestamp(civil).offset() {
            AmbiguousOffset::Unambiguous { offset } => at(offset),
            AmbiguousOffset::Fold { before, .. } => at(before),
            AmbiguousOffset::Gap { before, after } => {
                // Read with the later offset, the time falls just before the
                // jump; the jump itself is the first moment that exists.
                let ahead = at(after);
                jiff::Timestamp::from_millisecond(ahead.0)
                    .ok()
                    .and_then(|instant| self.rules.following(instant).next())
                    .map_or_else(
                        || at(before),
                        |jump| Timestamp(jump.timestamp().as_millisecond()),
                    )
            }
        }
    }

    /// The zone in plain words for "Times are in …": "Dubai time", "UTC",
    /// or an offset such as "UTC+5:30" for a zone with no place name.
    pub fn label(&self, now: Timestamp) -> String {
        let offset = offset_words(self.offset_minutes_at(now));
        if !self.found {
            return format!("{offset} (Sovra could not find this computer's time zone)");
        }
        self.name().and_then(place_words).unwrap_or(offset)
    }

    /// `2026-12-07T18:30:00+04:00`: an instant as this zone's clock shows it,
    /// with the offset written so it cannot be mistaken for UTC.
    pub fn rfc3339(&self, at: Timestamp) -> String {
        let local = self.local(at);
        let (year, month, day) = civil_from_days(local.days);
        let seconds = at.0.div_euclid(1_000).rem_euclid(60);
        let offset = self.offset_minutes_at(at);
        let sign = if offset < 0 { '-' } else { '+' };
        format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{seconds:02}{sign}{:02}:{:02}",
            local.hour,
            local.minute,
            offset.abs() / 60,
            offset.abs() % 60
        )
    }

    /// How long ago something was, as a person would say it: "just now", "5
    /// minutes ago", "this morning", "yesterday", "on 4 January". A clock that
    /// was set back can make it later than now, and that is just now.
    pub fn ago_words(&self, at: Timestamp, now: Timestamp) -> String {
        let minutes = now.0.saturating_sub(at.0) / 60_000;
        let (then, today) = (self.local(at), self.local(now));
        match (minutes, today.days - then.days) {
            (..1, _) => "just now".to_owned(),
            (1, _) => "a minute ago".to_owned(),
            (..60, _) => format!("{minutes} minutes ago"),
            (_, ..=0) => match then.hour {
                0..12 => "this morning",
                12..18 => "this afternoon",
                _ => "this evening",
            }
            .to_owned(),
            (_, 1) => "yesterday".to_owned(),
            _ => {
                let (year, month, day) = civil_from_days(then.days);
                let (this_year, ..) = civil_from_days(today.days);
                // The year goes without saying when it is this one.
                if year == this_year {
                    format!("on {day} {}", month_name(month))
                } else {
                    format!("on {day} {} {year}", month_name(month))
                }
            }
        }
    }

    /// The day of something close by, as a person would say it: "today",
    /// "tomorrow", "yesterday", else "20 December", with the year when that is
    /// not this one.
    pub fn near_day_words(&self, at: Timestamp, now: Timestamp) -> String {
        let (then, today) = (self.local(at).days, self.local(now).days);
        match then - today {
            -1 => return "yesterday".to_owned(),
            0 => return "today".to_owned(),
            1 => return "tomorrow".to_owned(),
            _ => {}
        }
        let (year, month, day) = civil_from_days(then);
        let (this_year, ..) = civil_from_days(today);
        if year == this_year {
            format!("{day} {}", month_name(month))
        } else {
            format!("{day} {} {year}", month_name(month))
        }
    }

    /// When something in a list happened, in a word or two, to go on from "Edited":
    /// "just now", "5 min ago", "2 hours ago", "yesterday", "Monday", else "18 July".
    pub fn short_ago_words(&self, at: Timestamp, now: Timestamp) -> String {
        let minutes = now.0.saturating_sub(at.0) / 60_000;
        let days = self.local(now).days - self.local(at).days;
        match (days, minutes) {
            // Minutes are minutes, also over midnight.
            (_, ..1) => "just now".to_owned(),
            (_, 1..60) => format!("{minutes} min ago"),
            (..=0, 60..120) => "1 hour ago".to_owned(),
            (..=0, _) => format!("{} hours ago", minutes / 60),
            (2..=6, _) => crate::civil_date_from_unix_days(self.local(at).days)
                .3
                .to_owned(),
            _ => self.near_day_words(at, now),
        }
    }

    /// `7 December 2026`: the day `at` falls on by this zone's clock, for
    /// pages that show when something happened to the day.
    pub fn day_words(&self, at: Timestamp) -> String {
        let (year, month, day) = civil_from_days(self.local(at).days);
        format!("{day} {} {year}", month_name(month))
    }

    /// `2026-12-07 (Monday)`: today's date on this zone's clock.
    pub fn date_words(&self, at: Timestamp) -> String {
        let (year, month, day, weekday) = crate::civil_date_from_unix_days(self.local(at).days);
        format!("{year:04}-{month:02}-{day:02} ({weekday})")
    }

    /// One line telling the AI the person's local date, time and zone, so
    /// "today", "tomorrow" and "what time is it" mean the person's, not UTC's.
    pub fn now_for_ai(&self, at: Timestamp) -> String {
        let local = self.local(at);
        let offset = offset_words(self.offset_minutes_at(at));
        let label = self.label(at);
        // "Dubai time, Asia/Dubai, UTC+4"; a zone with no place name is just its offset.
        let mut zone = vec![label.clone()];
        if let Some(name) = self.name().filter(|_| label != "UTC" && label != offset) {
            zone.push(name.to_owned());
        }
        if !label.starts_with(&offset) {
            zone.push(offset);
        }
        format!(
            "The user's local date and time is {} {:02}:{:02} ({}). Use it for \"today\", \
             \"tomorrow\", \"this week\" and any time the user mentions; say times in this \
             zone unless the user asks for another.",
            self.date_words(at),
            local.hour,
            local.minute,
            zone.join(", "),
        )
    }

    /// The instant a date on this zone's clock begins (its first moment,
    /// after any gap). `None` for a date that does not exist.
    pub fn start_of_day(&self, year: i64, month: i64, day: i64) -> Option<Timestamp> {
        let days = days_from_civil(year, month, day);
        (civil_from_days(days) == (year, month, day))
            .then(|| self.instant(LocalTime::new(days, 0, 0)))
    }
}

/// The name of a month, counted from 1.
pub(crate) fn month_name(month: i64) -> &'static str {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    usize::try_from(month - 1)
        .ok()
        .and_then(|index| MONTHS.get(index))
        .copied()
        .unwrap_or("January")
}

fn fixed(minutes: i32) -> TimeZone {
    Offset::from_seconds(minutes.clamp(-1_500, 1_500) * 60).map_or(TimeZone::UTC, TimeZone::fixed)
}

/// `Asia/Dubai` → "Dubai time"; `America/Argentina/Buenos_Aires` → "Buenos
/// Aires time". UTC is just "UTC". `Etc/GMT-4`-style names have no place.
fn place_words(name: &str) -> Option<String> {
    let utc = [
        "UTC",
        "UCT",
        "GMT",
        "Zulu",
        "Universal",
        "Etc/UTC",
        "Etc/UCT",
        "Etc/GMT",
        "Etc/Zulu",
        "Etc/Universal",
    ];
    if utc.contains(&name) {
        return Some("UTC".to_owned());
    }
    if name.starts_with("Etc/") || !name.contains('/') {
        return None;
    }
    let place = name.rsplit('/').next()?.replace('_', " ");
    Some(format!("{place} time"))
}

/// `UTC+4`, `UTC-5`, `UTC+5:30`; plain `UTC` at zero.
pub(crate) fn offset_words(minutes: i32) -> String {
    if minutes == 0 {
        return "UTC".to_owned();
    }
    let sign = if minutes < 0 { '-' } else { '+' };
    let (hours, rest) = (minutes.abs() / 60, minutes.abs() % 60);
    if rest == 0 {
        format!("UTC{sign}{hours}")
    } else {
        format!("UTC{sign}{hours}:{rest:02}")
    }
}

/// A time on the clock with no zone: a day (counted from 1970-01-01) and an
/// hour and minute. Saved as `2026-12-08T09:00`. Orders by date, then time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct LocalTime {
    pub(crate) days: i64,
    pub(crate) hour: u8,
    pub(crate) minute: u8,
}

impl LocalTime {
    pub(crate) fn new(days: i64, hour: u8, minute: u8) -> Self {
        Self { days, hour, minute }
    }

    /// The day this falls on, short enough for the end of a line: "Today",
    /// "Tomorrow", "Yesterday", "Fri" for the days just ahead, else "14 May",
    /// with the year when that is not this one.
    pub fn short_day(self, now: Self) -> String {
        match self.days - now.days {
            -1 => return "Yesterday".to_owned(),
            0 => return "Today".to_owned(),
            1 => return "Tomorrow".to_owned(),
            2..=6 => {
                let (.., weekday) = crate::civil_date_from_unix_days(self.days);
                return weekday.chars().take(3).collect();
            }
            _ => {}
        }
        let (year, month, day) = civil_from_days(self.days);
        let month: String = month_name(month).chars().take(3).collect();
        let (this_year, ..) = civil_from_days(now.days);
        if year == this_year {
            format!("{day} {month}")
        } else {
            format!("{day} {month} {year}")
        }
    }

    /// The hour on the wall, 0 to 23.
    #[must_use]
    pub fn hour(&self) -> u8 {
        self.hour
    }

    fn local_ms(self) -> i64 {
        self.days * DAY_MS + i64::from(self.hour) * HOUR_MS + i64::from(self.minute) * MINUTE_MS
    }

    fn civil(self) -> Option<jiff::civil::DateTime> {
        let (year, month, day) = civil_from_days(self.days);
        jiff::civil::DateTime::new(
            i16::try_from(year).ok()?,
            i8::try_from(month).ok()?,
            i8::try_from(day).ok()?,
            i8::try_from(self.hour).ok()?,
            i8::try_from(self.minute).ok()?,
            0,
            0,
        )
        .ok()
    }
}

impl From<LocalTime> for String {
    fn from(time: LocalTime) -> Self {
        let (year, month, day) = civil_from_days(time.days);
        format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}",
            time.hour, time.minute
        )
    }
}

impl TryFrom<String> for LocalTime {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let bad = || format!("not a time on the clock: {text}");
        let (date, clock) = text.split_once('T').ok_or_else(bad)?;
        let mut date = date.splitn(3, '-');
        let number = |part: Option<&str>| part.and_then(|value| value.parse::<i64>().ok());
        let (year, month, day) = (
            number(date.next()).ok_or_else(bad)?,
            number(date.next()).ok_or_else(bad)?,
            number(date.next()).ok_or_else(bad)?,
        );
        let (hour, minute) = clock.split_once(':').ok_or_else(bad)?;
        let hour: u8 = hour.parse().map_err(|_| bad())?;
        let minute: u8 = minute
            .get(..2)
            .unwrap_or(minute)
            .parse()
            .map_err(|_| bad())?;
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
            return Err(bad());
        }
        Ok(Self::new(days_from_civil(year, month, day), hour, minute))
    }
}

/// Year, month and day for a day count since 1970-01-01 (proleptic
/// Gregorian; Howard Hinnant's algorithm, years starting in March).
pub(crate) fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// The day count since 1970-01-01 for a civil date; the inverse of
/// [`civil_from_days`].
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_at_the_end_of_a_line_is_short_and_never_ambiguous() {
        let at = |text: &str| LocalTime::try_from(text.to_owned()).unwrap();
        // A Monday, late: the day counts and not the hours between.
        let now = at("2026-12-07T23:50");
        let short = |text: &str| at(text).short_day(now);
        assert_eq!(short("2026-12-07T00:05"), "Today");
        assert_eq!(short("2026-12-08T00:05"), "Tomorrow");
        assert_eq!(short("2026-12-06T09:00"), "Yesterday");
        assert_eq!(short("2026-12-11T09:00"), "Fri");
        assert_eq!(short("2026-12-13T09:00"), "Sun");
        // A week ahead is Monday again, so the date is said.
        assert_eq!(short("2026-12-14T09:00"), "14 Dec");
        assert_eq!(short("2026-05-14T09:00"), "14 May");
        assert_eq!(short("2027-01-02T09:00"), "2 Jan 2027");
    }

    #[test]
    fn how_long_ago_something_was_is_said_as_a_person_would() {
        let zone = LocalZone::utc();
        let minute = 60_000;
        let hour = 60 * minute;
        let day = 24 * hour;
        // The afternoon of a day in the middle of a year.
        let now = Timestamp(200 * day + 20 * hour);
        let ago = |back: i64| zone.ago_words(Timestamp(now.0 - back), now);
        assert_eq!(ago(0), "just now");
        assert_eq!(ago(-hour), "just now");
        assert_eq!(ago(minute), "a minute ago");
        assert_eq!(ago(25 * minute), "25 minutes ago");
        assert_eq!(ago(90 * minute), "this evening");
        assert_eq!(ago(4 * hour), "this afternoon");
        assert_eq!(ago(11 * hour), "this morning");
        assert_eq!(ago(day), "yesterday");
        assert_eq!(ago(2 * day), "on 18 July");
        assert_eq!(ago(250 * day), "on 12 November 1969");
        let day_of = |back: i64| zone.near_day_words(Timestamp(now.0 - back), now);
        assert_eq!(day_of(4 * hour), "today");
        assert_eq!(day_of(21 * hour), "yesterday");
        assert_eq!(day_of(-5 * hour), "tomorrow");
        assert_eq!(day_of(2 * day), "18 July");
        assert_eq!(day_of(-200 * day), "5 February 1971");
    }

    #[test]
    fn a_time_on_the_clock_saves_and_reads_back() {
        let time = LocalTime::new(days_from_civil(2026, 12, 8), 9, 5);
        assert_eq!(String::from(time), "2026-12-08T09:05");
        assert_eq!(LocalTime::try_from("2026-12-08T09:05".to_owned()), Ok(time));
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert!(LocalTime::try_from("tomorrow".to_owned()).is_err());
    }

    /// The AI is told the person's own date and time, not UTC's: late on
    /// Monday evening in New York it is already Tuesday in UTC.
    #[test]
    fn the_ai_hears_the_local_date_and_time() {
        let new_york = LocalZone::new(TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").expect("rules"));
        // 2026-12-08 02:30 UTC is 21:30 on Monday 7 December in New York.
        let at = Timestamp(days_from_civil(2026, 12, 8) * DAY_MS + 2 * HOUR_MS + 30 * MINUTE_MS);
        assert_eq!(new_york.date_words(at), "2026-12-07 (Monday)");
        assert_eq!(new_york.rfc3339(at), "2026-12-07T21:30:00-05:00");
        let line = new_york.now_for_ai(at);
        assert!(line.contains("2026-12-07 (Monday) 21:30"), "{line}");
        assert!(line.contains("UTC-5"), "{line}");
        assert_eq!(
            LocalZone::fixed_offset(330).rfc3339(Timestamp(0)),
            "1970-01-01T05:30:00+05:30"
        );
        assert_eq!(
            new_york.start_of_day(2026, 12, 7),
            Some(Timestamp(
                days_from_civil(2026, 12, 7) * DAY_MS + 5 * HOUR_MS
            ))
        );
        assert_eq!(new_york.start_of_day(2026, 2, 30), None);
    }

    /// 22:00 UTC on 7 December is already 8 December in Dubai and still the
    /// 7th in New York; a page shows the person's own day.
    #[test]
    fn a_day_is_the_persons_own_day() {
        let at = Timestamp(days_from_civil(2026, 12, 7) * DAY_MS + 22 * HOUR_MS);
        let dubai = LocalZone::new(TimeZone::posix("<+04>-4").expect("rules"));
        let new_york = LocalZone::new(TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").expect("rules"));
        assert_eq!(dubai.day_words(at), "8 December 2026");
        assert_eq!(new_york.day_words(at), "7 December 2026");
        assert_eq!(LocalZone::utc().day_words(Timestamp(0)), "1 January 1970");
        assert_eq!(
            LocalZone::utc().day_words(Timestamp(-DAY_MS)),
            "31 December 1969"
        );
    }

    #[test]
    fn zones_are_named_in_plain_words() {
        assert_eq!(place_words("Asia/Dubai").as_deref(), Some("Dubai time"));
        assert_eq!(
            place_words("America/Argentina/Buenos_Aires").as_deref(),
            Some("Buenos Aires time")
        );
        assert_eq!(place_words("Etc/UTC").as_deref(), Some("UTC"));
        assert_eq!(place_words("Etc/GMT-4"), None);
        assert_eq!(LocalZone::fixed_offset(330).label(Timestamp(0)), "UTC+5:30");
        assert_eq!(LocalZone::fixed_offset(-240).label(Timestamp(0)), "UTC-4");
        assert_eq!(LocalZone::utc().label(Timestamp(0)), "UTC");
        assert!(
            LocalZone::unknown(240)
                .label(Timestamp(0))
                .contains("could not find")
        );
    }

    #[test]
    fn a_list_says_when_in_a_word_or_two() {
        const HOUR: i64 = 3_600_000;
        // Monday 20 July 1970, 10:00.
        let now = Timestamp(200 * DAY_MS + 10 * HOUR);
        for (ms, when) in [
            // A clock that was set back.
            (-HOUR, "just now"),
            (5 * 60_000, "5 min ago"),
            (HOUR, "1 hour ago"),
            (9 * HOUR, "9 hours ago"),
            // Only eleven hours, but on the day before.
            (11 * HOUR, "yesterday"),
            (2 * DAY_MS, "Saturday"),
            (6 * DAY_MS, "Tuesday"),
            (7 * DAY_MS, "13 July"),
            (250 * DAY_MS, "12 November 1969"),
        ] {
            let said = LocalZone::utc().short_ago_words(Timestamp(now.0 - ms), now);
            assert_eq!(said, when, "{ms}");
        }
        let after_midnight = Timestamp(200 * DAY_MS + 3 * 60_000);
        let before = Timestamp(after_midnight.0 - 5 * 60_000);
        assert_eq!(
            LocalZone::utc().short_ago_words(before, after_midnight),
            "5 min ago"
        );
    }
}
